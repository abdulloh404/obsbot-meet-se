mod camera;
mod controls;
mod obsbot;
mod vendor_view;

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk::glib::translate::ToGlibPtr;
use gtk::prelude::*;
use gtk::{Align, Orientation};

use camera::{Camera, Control, Device};
use controls::{CameraSlot, ControlRow};

const APP_ID: &str = "io.github.obsbot_meet_se";
const PAGE_TITLES: [&str; 3] = ["Image", "Lens & framing", "Other controls"];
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

struct Ui {
    picker: gtk::DropDown,
    picker_model: gtk::StringList,
    selecting: Cell<bool>,
    devices: RefCell<Vec<Device>>,
    camera: CameraSlot,
    rows: RefCell<Rc<Vec<ControlRow>>>,
    pages: [gtk::Box; 3],
    vendor: gtk::Box,
    status: gtk::Label,
}

fn main() -> gtk::glib::ExitCode {
    let app = gtk::Application::builder().application_id(APP_ID).build();
    app.connect_activate(|app| {
        if let Some(window) = app.active_window() {
            window.present();
        } else {
            build_window(app);
        }
    });
    app.run()
}

fn build_window(app: &gtk::Application) {
    if let Some(settings) = gtk::Settings::default() {
        settings.set_gtk_application_prefer_dark_theme(true);
    }
    let css = gtk::CssProvider::new();
    css.load_from_data(include_str!("style.css"));
    gtk::style_context_add_provider_for_display(
        &gtk::gdk::Display::default().expect("GTK display"),
        &css,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );

    let stack = gtk::Stack::new();
    stack.set_hexpand(true);
    stack.set_vexpand(true);
    stack.set_hhomogeneous(false);
    let image = add_page(&stack, "image", PAGE_TITLES[0]);
    let lens = add_page(&stack, "lens", PAGE_TITLES[1]);
    let advanced = add_page(&stack, "advanced", PAGE_TITLES[2]);
    let vendor = add_page(&stack, "obsbot", "OBSBOT");

    let tabs = gtk::StackSwitcher::new();
    tabs.set_stack(Some(&stack));
    tabs.add_css_class("settings-tabs");
    let header = gtk::HeaderBar::builder().title_widget(&tabs).build();
    header.add_css_class("toolbar");

    let window = gtk::ApplicationWindow::builder()
        .application(app)
        .title("OBSBOT Meet SE")
        .default_width(720)
        .default_height(720)
        .build();
    window.set_titlebar(Some(&header));

    let picker_model = gtk::StringList::new(&[]);
    let picker = gtk::DropDown::new(Some(picker_model.clone()), None::<gtk::Expression>);
    picker.set_hexpand(true);
    set_accessible_label(&picker, "Camera");
    let camera_section = gtk::Box::new(Orientation::Vertical, 0);
    camera_section.add_css_class("camera-section");
    let camera_panel = append_section(&camera_section, "Camera");
    let camera_row = gtk::Box::new(Orientation::Horizontal, 12);
    camera_row.add_css_class("camera-row");
    let icon = gtk::Image::from_icon_name("camera-web-symbolic");
    icon.set_pixel_size(18);
    let refresh = gtk::Button::with_label("Refresh");
    refresh.set_tooltip_text(Some("Find cameras and reload their current settings"));
    camera_row.append(&icon);
    camera_row.append(&picker);
    camera_row.append(&refresh);
    camera_panel.append(&camera_row);

    let status = gtk::Label::builder().xalign(0.0).wrap(true).build();
    status.add_css_class("status");
    let content = gtk::Box::new(Orientation::Vertical, 0);
    content.add_css_class("camera-window");
    content.append(&camera_section);
    content.append(&stack);
    content.append(&status);
    window.set_child(Some(&content));

    let ui = Rc::new(Ui {
        picker,
        picker_model,
        selecting: Cell::new(false),
        devices: RefCell::new(Vec::new()),
        camera: Rc::new(RefCell::new(None)),
        rows: RefCell::new(Rc::new(Vec::new())),
        pages: [image, lens, advanced],
        vendor,
        status,
    });
    let listener = Rc::downgrade(&ui);
    ui.picker.connect_selected_notify(move |_| {
        if let Some(ui) = listener.upgrade().filter(|ui| !ui.selecting.get()) {
            ui.load_camera();
        }
    });
    let listener = Rc::downgrade(&ui);
    refresh.connect_clicked(move |_| {
        if let Some(ui) = listener.upgrade() {
            ui.rescan();
        }
    });
    window.connect_close_request({
        let ui = Rc::clone(&ui);
        move |_| {
            ui.camera.replace(None);
            gtk::glib::Propagation::Proceed
        }
    });

    ui.rescan();
    window.present();
}

impl Ui {
    fn selected_device(&self) -> Option<Device> {
        self.devices
            .borrow()
            .get(self.picker.selected() as usize)
            .cloned()
    }

    fn rescan(&self) {
        let previous = self.selected_device().map(|device| device.path);
        self.camera.replace(None);
        self.selecting.set(true);
        match camera::devices() {
            Ok(devices) => {
                let index =
                    previous.and_then(|path| devices.iter().position(|device| device.path == path));
                let labels: Vec<String> = devices
                    .iter()
                    .map(|device| format!("{}  ·  {}", device.name, device.path.display()))
                    .collect();
                let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
                self.devices.replace(devices);
                self.picker_model
                    .splice(0, self.picker_model.n_items(), &labels);
                self.picker.set_sensitive(!labels.is_empty());
                self.picker.set_selected(if labels.is_empty() {
                    gtk::INVALID_LIST_POSITION
                } else {
                    index.unwrap_or(0) as u32
                });
                self.selecting.set(false);
                self.load_camera();
            }
            Err(error) => {
                self.devices.replace(Vec::new());
                self.picker_model
                    .splice(0, self.picker_model.n_items(), &[]);
                self.picker.set_sensitive(false);
                self.selecting.set(false);
                self.clear_pages();
                let message = if error.kind() == std::io::ErrorKind::NotFound {
                    "Connect a V4L2 camera, then select Refresh.".to_owned()
                } else {
                    format!("Camera discovery failed · {error}")
                };
                self.show_camera_error(&message);
            }
        }
    }

    fn clear_pages(&self) {
        self.camera.replace(None);
        self.rows.replace(Rc::new(Vec::new()));
        for page in self.pages.iter().chain(std::iter::once(&self.vendor)) {
            clear(page);
        }
    }

    fn load_camera(&self) {
        self.clear_pages();
        let Some(device) = self.selected_device() else {
            self.show_camera_error("Connect a V4L2 camera, then select Refresh.");
            return;
        };
        let camera = match Camera::open(&device.path) {
            Ok(camera) => camera,
            Err(error) => {
                self.show_camera_error(&format!(
                    "Could not open {} · {error}",
                    device.path.display()
                ));
                return;
            }
        };
        match camera.controls() {
            Ok(controls) => {
                let mut rows = Vec::with_capacity(controls.len());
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
                    let panel = append_section(&self.pages[page], title);
                    for (index, control) in controls.into_iter().enumerate() {
                        if index > 0 {
                            panel.append(&gtk::Separator::new(Orientation::Horizontal));
                        }
                        let row = ControlRow::new(&camera, control);
                        panel.append(&row.widget);
                        rows.push(row);
                    }
                }
                for (index, has_controls) in populated.into_iter().enumerate() {
                    if !has_controls {
                        let panel = append_section(&self.pages[index], PAGE_TITLES[index]);
                        append_message(
                            &panel,
                            "No controls in this section for the selected camera.",
                        );
                    }
                }
                self.status.set_text(&format!(
                    "{} V4L2 controls · {}",
                    rows.len(),
                    device.path.display()
                ));
                self.status.remove_css_class("error-status");
                let rows = Rc::new(rows);
                ControlRow::connect(&rows, &self.camera, &self.status);
                self.rows.replace(rows);
                self.camera.replace(Some(camera));
            }
            Err(error) => {
                let message = format!("Could not read V4L2 controls · {error}");
                for (page, title) in self.pages.iter().zip(PAGE_TITLES) {
                    let panel = append_section(page, title);
                    append_message(&panel, &message);
                }
                self.status.set_text(&message);
                self.status.add_css_class("error-status");
            }
        }
        vendor_view::load(&self.vendor, &device.path, &self.status);
    }

    fn show_camera_error(&self, message: &str) {
        for page in self.pages.iter().chain(std::iter::once(&self.vendor)) {
            let panel = append_section(page, "Camera unavailable");
            append_message(&panel, message);
        }
        self.status.set_text(message);
        self.status.add_css_class("error-status");
    }
}

fn add_page(stack: &gtk::Stack, name: &str, title: &str) -> gtk::Box {
    let page = gtk::Box::new(Orientation::Vertical, 24);
    page.add_css_class("control-page");
    page.set_valign(Align::Start);
    let scroll = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Automatic)
        .child(&page)
        .build();
    stack.add_titled(&scroll, Some(name), title);
    page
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

fn clear(container: &gtk::Box) {
    while let Some(child) = container.first_child() {
        container.remove(&child);
    }
}

fn append_message(container: &gtk::Box, text: &str) {
    let message = gtk::Label::builder()
        .label(text)
        .wrap(true)
        .xalign(0.0)
        .build();
    message.add_css_class("empty-message");
    container.append(&message);
}

fn append_section(parent: &gtk::Box, title: &str) -> gtk::Box {
    let section = gtk::Box::new(Orientation::Vertical, 12);
    section.add_css_class("settings-section");
    let heading = gtk::Label::builder().label(title).xalign(0.0).build();
    heading.add_css_class("section-title");
    section.append(&heading);
    let card = gtk::Box::new(Orientation::Vertical, 0);
    card.add_css_class("control-panel");
    section.append(&card);
    parent.append(&section);
    card
}

fn set_accessible_label(widget: &impl IsA<gtk::Widget>, label: &str) {
    unsafe extern "C" {
        fn gtk_accessible_update_property_value(
            accessible: *mut gtk::ffi::GtkAccessible,
            count: std::ffi::c_int,
            properties: *mut gtk::ffi::GtkAccessibleProperty,
            values: *const gtk::glib::gobject_ffi::GValue,
        );
    }

    let mut property = gtk::ffi::GTK_ACCESSIBLE_PROPERTY_LABEL;
    let label = label.to_value();
    unsafe {
        gtk_accessible_update_property_value(
            widget.as_ref().as_ptr().cast(),
            1,
            &mut property,
            label.to_glib_none().0,
        );
    }
}
