use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use adw::prelude::*;
use gtk::glib;

use crate::camera::{self, Camera, Control, Device};

use super::{
    controls::{CameraSlot, ControlPreview, ControlRow},
    defaults::Defaults,
    tab_actions::TabActions,
    vendor_view::{self, VendorPreview},
};

const PAGES: [(&str, &str); 3] = [
    ("Image", "image-x-generic-symbolic"),
    ("Lens & framing", "camera-photo-symbolic"),
    ("Other controls", "preferences-system-symbolic"),
];
const CONTROL_SECTIONS: [(usize, &str); 8] = [
    (0, "Picture"),
    (0, "Exposure & lighting"),
    (0, "White balance"),
    (1, "Focus"),
    (1, "Zoom"),
    (1, "Pan & tilt"),
    (1, "Lens settings"),
    (2, "Other controls"),
];

pub(super) fn present(app: &adw::Application) {
    if let Some(window) = app.active_window() {
        window.present();
        return;
    }

    let window = adw::ApplicationWindow::builder()
        .application(app)
        .title("OBSBOT Meet SE")
        .default_width(640)
        .default_height(720)
        .build();
    let stack = adw::ViewStack::new();
    let footer = gtk::Stack::builder()
        .vhomogeneous(false)
        .margin_start(12)
        .margin_end(12)
        .margin_top(8)
        .margin_bottom(16)
        .build();
    let pages = PAGES.map(|(title, icon)| SettingsPage::new(&stack, &footer, title, icon));
    let vendor = SettingsPage::new(&stack, &footer, "OBSBOT", "camera-web-symbolic");
    stack
        .bind_property("visible-child-name", &footer, "visible-child-name")
        .sync_create()
        .build();

    let switcher = adw::ViewSwitcher::builder()
        .stack(&stack)
        .policy(adw::ViewSwitcherPolicy::Wide)
        .build();
    let header = adw::HeaderBar::builder()
        .centering_policy(adw::CenteringPolicy::Strict)
        .title_widget(&switcher)
        .build();
    let scroll_area = adw::ToastOverlay::new();
    scroll_area.set_child(Some(&stack));
    scroll_area.set_vexpand(true);
    let bottom_bar = adw::Clamp::builder().child(&footer).build();
    let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
    content.append(&header);
    content.append(&scroll_area);
    content.append(&bottom_bar);
    window.set_content(Some(&content));

    let picker_model = gtk::StringList::new(&[]);
    let camera_controls: Vec<_> = pages
        .iter()
        .chain(std::iter::once(&vendor))
        .map(|page| add_camera_controls(page, &picker_model))
        .collect();
    let status = camera_controls[0].2.clone();
    for (_, _, row) in camera_controls.iter().skip(1) {
        status
            .bind_property("subtitle", row, "subtitle")
            .sync_create()
            .build();
    }

    let presenter = Rc::new(SettingsPresenter {
        pickers: camera_controls
            .iter()
            .map(|(picker, _, _)| picker.clone())
            .collect(),
        picker_model,
        selecting: Cell::new(false),
        selected: Cell::new(gtk::INVALID_LIST_POSITION),
        devices: RefCell::new(Vec::new()),
        camera: Rc::new(RefCell::new(None)),
        defaults: Rc::new(Defaults::load()),
        v4l2_previews: RefCell::new(Vec::new()),
        vendor_preview: RefCell::new(None),
        pages,
        vendor,
        status,
    });
    for (picker, refresh, _) in camera_controls {
        let listener = Rc::downgrade(&presenter);
        picker.connect_selected_notify(move |picker| {
            if let Some(presenter) = listener
                .upgrade()
                .filter(|presenter| !presenter.selecting.get())
            {
                presenter.select_camera(picker.selected());
            }
        });
        let listener = Rc::downgrade(&presenter);
        refresh.connect_clicked(move |_| {
            if let Some(presenter) = listener.upgrade() {
                presenter.rescan();
            }
        });
    }
    let listener = Rc::downgrade(&presenter);
    stack.connect_visible_child_notify(move |stack| {
        let (Some(presenter), Some(page)) = (
            listener.upgrade(),
            stack.visible_child().and_downcast::<adw::PreferencesPage>(),
        ) else {
            return;
        };
        if let Some(index) = presenter
            .pages
            .iter()
            .position(|settings| settings.widget == page)
            && let Some(preview) = presenter.v4l2_previews.borrow().get(index)
        {
            preview.refresh();
        }
    });
    window.connect_close_request({
        let presenter = Rc::clone(&presenter);
        move |_| {
            if presenter.needs_resolution() {
                return glib::Propagation::Stop;
            }
            presenter.camera.replace(None);
            glib::Propagation::Proceed
        }
    });

    presenter.rescan();
    window.present();
}

fn add_camera_controls(
    page: &SettingsPage,
    model: &gtk::StringList,
) -> (adw::ComboRow, gtk::Button, adw::ActionRow) {
    let group = adw::PreferencesGroup::builder().title("Camera").build();
    let picker = adw::ComboRow::builder()
        .title("Video device")
        .model(model)
        .use_subtitle(true)
        .build();
    let row = adw::ActionRow::builder()
        .title("Status")
        .subtitle_lines(2)
        .build();
    let refresh = gtk::Button::builder()
        .label("Refresh")
        .tooltip_text("Find cameras and reload their current settings")
        .valign(gtk::Align::Center)
        .build();
    row.add_suffix(&refresh);
    group.add(&picker);
    group.add(&row);
    page.widget.add(&group);
    (picker, refresh, row)
}

pub(super) struct SettingsPage {
    widget: adw::PreferencesPage,
    footer: adw::PreferencesGroup,
    sections: RefCell<Vec<adw::PreferencesGroup>>,
    actions: RefCell<Option<Rc<TabActions>>>,
}

impl SettingsPage {
    fn new(stack: &adw::ViewStack, footer_stack: &gtk::Stack, title: &str, icon: &str) -> Self {
        let widget = adw::PreferencesPage::new();
        stack
            .add_titled(&widget, Some(title), title)
            .set_icon_name(Some(icon));
        let footer = adw::PreferencesGroup::new();
        footer_stack.add_named(&footer, Some(title));
        Self {
            widget,
            footer,
            sections: RefCell::new(Vec::new()),
            actions: RefCell::new(None),
        }
    }

    pub(super) fn add_section(&self, title: &str) -> adw::PreferencesGroup {
        let group = adw::PreferencesGroup::builder().title(title).build();
        self.widget.add(&group);
        self.sections.borrow_mut().push(group.clone());
        group
    }

    fn clear_sections(&self) {
        if let Some(actions) = self.actions.take() {
            self.footer.remove(&actions.row);
        }
        for group in self.sections.borrow_mut().drain(..) {
            self.widget.remove(&group);
        }
    }

    fn add_actions(&self) -> Rc<TabActions> {
        let actions = Rc::new(TabActions::new());
        self.footer.add(&actions.row);
        self.actions.replace(Some(Rc::clone(&actions)));
        actions
    }

    fn has_pending_changes(&self) -> bool {
        self.actions
            .borrow()
            .as_ref()
            .is_some_and(|actions| actions.has_pending())
    }
}

struct SettingsPresenter {
    pickers: Vec<adw::ComboRow>,
    picker_model: gtk::StringList,
    selecting: Cell<bool>,
    selected: Cell<u32>,
    devices: RefCell<Vec<Device>>,
    camera: CameraSlot,
    defaults: Rc<Defaults>,
    v4l2_previews: RefCell<Vec<Rc<ControlPreview>>>,
    vendor_preview: RefCell<Option<Rc<VendorPreview>>>,
    pages: [SettingsPage; 3],
    vendor: SettingsPage,
    status: adw::ActionRow,
}

impl SettingsPresenter {
    fn needs_resolution(&self) -> bool {
        let pending = self
            .pages
            .iter()
            .chain(std::iter::once(&self.vendor))
            .any(SettingsPage::has_pending_changes);
        if pending {
            report_action(&self.status, "Apply or cancel the pending changes first.");
        }
        pending
    }

    fn selected_device(&self) -> Option<Device> {
        self.devices
            .borrow()
            .get(self.selected.get() as usize)
            .cloned()
    }

    fn set_picker_selection(&self, selected: u32) {
        self.selected.set(selected);
        for picker in &self.pickers {
            picker.set_selected(selected);
            picker.set_sensitive(selected != gtk::INVALID_LIST_POSITION);
        }
    }

    fn select_camera(&self, selected: u32) {
        let pending = self.needs_resolution();
        self.selecting.set(true);
        self.set_picker_selection(if pending {
            self.selected.get()
        } else {
            selected
        });
        self.selecting.set(false);
        if !pending {
            self.load_camera();
        }
    }

    fn rescan(&self) {
        if self.needs_resolution() {
            return;
        }
        let previous = self.selected_device().map(|device| device.path);
        self.camera.replace(None);
        self.selecting.set(true);
        match camera::devices() {
            Ok(devices) => {
                let selected =
                    previous.and_then(|path| devices.iter().position(|device| device.path == path));
                let labels: Vec<String> = devices
                    .iter()
                    .map(|device| {
                        let name = device.name.trim();
                        let name = name
                            .split_once(':')
                            .filter(|(model, alias)| model.trim() == alias.trim())
                            .map_or(name, |(model, _)| model.trim());
                        format!("{name} · {}", device.path.display())
                    })
                    .collect();
                let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
                self.devices.replace(devices);
                self.picker_model
                    .splice(0, self.picker_model.n_items(), &labels);
                self.set_picker_selection(if labels.is_empty() {
                    gtk::INVALID_LIST_POSITION
                } else {
                    selected.unwrap_or(0) as u32
                });
                self.selecting.set(false);
                self.load_camera();
            }
            Err(error) => {
                self.devices.replace(Vec::new());
                self.picker_model
                    .splice(0, self.picker_model.n_items(), &[]);
                self.set_picker_selection(gtk::INVALID_LIST_POSITION);
                self.selecting.set(false);
                self.clear_pages();
                let message = if error.kind() == std::io::ErrorKind::NotFound {
                    "Connect a V4L2 camera, then select Refresh.".to_owned()
                } else {
                    format!("Camera discovery failed · {error}")
                };
                set_row_subtitle(&self.status, &message);
            }
        }
    }

    fn clear_pages(&self) {
        self.v4l2_previews.borrow_mut().clear();
        self.vendor_preview.replace(None);
        self.camera.replace(None);
        for page in self.pages.iter().chain(std::iter::once(&self.vendor)) {
            page.clear_sections();
        }
    }

    fn load_camera(&self) {
        self.clear_pages();
        let Some(device) = self.selected_device() else {
            set_row_subtitle(&self.status, "Connect a V4L2 camera, then select Refresh.");
            return;
        };
        let camera = match Camera::open(&device.path) {
            Ok(camera) => camera,
            Err(error) => {
                set_row_subtitle(
                    &self.status,
                    &format!("Could not open {} · {error}", device.path.display()),
                );
                return;
            }
        };
        let actions = self.pages.each_ref().map(SettingsPage::add_actions);
        let vendor_actions = self.vendor.add_actions();
        match camera.controls() {
            Ok(controls) => {
                let count = controls.len();
                let mut rows: [Vec<ControlRow>; 3] = Default::default();
                let mut sections: [Vec<Control>; CONTROL_SECTIONS.len()] = Default::default();
                for control in controls {
                    sections[section_index(control)].push(control);
                }
                let mut populated = [false; 3];
                for ((page, title), controls) in CONTROL_SECTIONS.into_iter().zip(sections) {
                    if controls.is_empty() {
                        continue;
                    }
                    populated[page] = true;
                    let group = self.pages[page].add_section(title);
                    for control in controls {
                        let row = ControlRow::new(&camera, control);
                        group.add(&row.widget);
                        rows[page].push(row);
                    }
                }
                for (index, has_controls) in populated.into_iter().enumerate() {
                    if !has_controls {
                        let group = self.pages[index].add_section(PAGES[index].0);
                        group.add(
                            &adw::ActionRow::builder()
                                .title("No controls available for this camera")
                                .build(),
                        );
                    }
                }
                set_row_subtitle(&self.status, &format!("{count} V4L2 controls"));
                self.camera.replace(Some(camera));
                self.v4l2_previews.replace(
                    rows.into_iter()
                        .zip(actions)
                        .map(|(rows, actions)| {
                            ControlPreview::connect(
                                rows,
                                &self.camera,
                                &self.status,
                                actions,
                                Rc::clone(&self.defaults),
                            )
                        })
                        .collect(),
                );
            }
            Err(error) => set_row_subtitle(
                &self.status,
                &format!("Could not read V4L2 controls · {error}"),
            ),
        }
        self.vendor_preview.replace(vendor_view::load(
            &self.vendor,
            &device.path,
            &self.status,
            vendor_actions,
        ));
    }
}

fn section_index(control: Control) -> usize {
    match control.id {
        0x0098_0911..=0x0098_0913 | 0x0098_0918 | 0x0098_091c | 0x009a_0901..=0x009a_0903 => 1,
        0x0098_090c | 0x0098_090e | 0x0098_090f | 0x0098_091a => 2,
        0x0098_0900..=0x0098_09ff => 0,
        0x009a_090a..=0x009a_090c | 0x009a_091c..=0x009a_091f => 3,
        0x009a_090d..=0x009a_090f => 4,
        0x009a_0904..=0x009a_0909 | 0x009a_0920..=0x009a_0921 => 5,
        0x009a_0910..=0x009a_0913 => 6,
        _ => 7,
    }
}

pub(super) fn set_row_subtitle(row: &adw::ActionRow, text: &str) {
    row.set_subtitle(&glib::markup_escape_text(text));
}

pub(super) fn report_action(row: &adw::ActionRow, text: &str) {
    let text = glib::markup_escape_text(text);
    row.set_subtitle(&text);
    if let Some(overlay) = row
        .ancestor(adw::ToastOverlay::static_type())
        .and_downcast::<adw::ToastOverlay>()
    {
        overlay.add_toast(adw::Toast::new(&text));
    }
}
