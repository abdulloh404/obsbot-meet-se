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

    let title = gtk::Label::new(Some("OBSBOT Meet SE"));
    title.add_css_class("window-title");
    let header = gtk::HeaderBar::builder().title_widget(&title).build();
    header.add_css_class("toolbar");
    let refresh = gtk::Button::with_label("Refresh");
    refresh.set_tooltip_text(Some("Find cameras and reload their current settings"));
    header.pack_end(&refresh);

    let window = gtk::ApplicationWindow::builder()
        .application(app)
        .title("OBSBOT Meet SE")
        .default_width(1000)
        .default_height(720)
        .build();
    window.set_titlebar(Some(&header));

    let picker_model = gtk::StringList::new(&[]);
    let picker = gtk::DropDown::new(Some(picker_model.clone()), None::<gtk::Expression>);
    picker.set_hexpand(true);
    set_accessible_label(&picker, "Camera");
    let camera_bar = gtk::Box::new(Orientation::Horizontal, 12);
    camera_bar.add_css_class("camera-bar");
    let icon = gtk::Image::from_icon_name("camera-web-symbolic");
    icon.set_pixel_size(18);
    camera_bar.append(&icon);
    let camera_label = gtk::Label::new(Some("Camera"));
    camera_label.add_css_class("control-title");
    camera_bar.append(&camera_label);
    camera_bar.append(&picker);

    let stack = gtk::Stack::new();
    stack.set_hexpand(true);
    stack.set_vexpand(true);
    stack.set_hhomogeneous(false);
    let image = add_page(&stack, "image", "Image");
    let lens = add_page(&stack, "lens", "Lens & framing");
    let advanced = add_page(&stack, "advanced", "Other controls");
    let vendor = add_page(&stack, "obsbot", "OBSBOT features");

    let sidebar = gtk::StackSidebar::new();
    sidebar.set_stack(&stack);
    sidebar.set_width_request(175);
    sidebar.add_css_class("navigation");
    let body = gtk::Box::new(Orientation::Horizontal, 0);
    body.set_vexpand(true);
    body.append(&sidebar);
    body.append(&stack);

    let status = gtk::Label::builder().xalign(0.0).wrap(true).build();
    status.add_css_class("status");
    let content = gtk::Box::new(Orientation::Vertical, 0);
    content.add_css_class("camera-window");
    content.append(&camera_bar);
    content.append(&body);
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
                let mut count = [0; 3];
                for control in controls {
                    let page = page_index(control);
                    let row = ControlRow::new(&camera, control);
                    if count[page] > 0 {
                        self.pages[page].append(&gtk::Separator::new(Orientation::Horizontal));
                    }
                    self.pages[page].append(&row.widget);
                    count[page] += 1;
                    rows.push(row);
                }
                for (page, count) in self.pages.iter().zip(count) {
                    if count == 0 {
                        append_message(
                            page,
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
                for page in &self.pages {
                    append_message(page, &message);
                }
                self.status.set_text(&message);
                self.status.add_css_class("error-status");
            }
        }
        vendor_view::load(&self.vendor, &device.path, &self.status);
    }

    fn show_camera_error(&self, message: &str) {
        for page in self.pages.iter().chain(std::iter::once(&self.vendor)) {
            append_message(page, message);
        }
        self.status.set_text(message);
        self.status.add_css_class("error-status");
    }
}

fn add_page(stack: &gtk::Stack, name: &str, title: &str) -> gtk::Box {
    let content = gtk::Box::new(Orientation::Vertical, 0);
    content.add_css_class("control-panel");
    let heading = gtk::Label::builder().label(title).xalign(0.0).build();
    heading.add_css_class("page-title");
    let page = gtk::Box::new(Orientation::Vertical, 18);
    page.add_css_class("control-page");
    page.set_valign(Align::Start);
    page.append(&heading);
    page.append(&content);
    let scroll = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Automatic)
        .child(&page)
        .build();
    stack.add_titled(&scroll, Some(name), title);
    content
}

fn page_index(control: Control) -> usize {
    match control.id {
        0x0098_0900..=0x0098_09ff | 0x009a_0901..=0x009a_0903 => 0,
        0x009a_0904..=0x009a_0913 | 0x009a_091c..=0x009a_0921 => 1,
        _ => 2,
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
