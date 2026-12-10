use std::path::Path;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gtk::prelude::*;
use gtk::{Align, Orientation};

use crate::append_message;
use crate::obsbot::{CONTROLS, VendorCamera, VendorControl};

static WRITE_LOCK: Mutex<()> = Mutex::new(());

pub fn load(page: &gtk::Box, path: &Path, status: &gtk::Label) {
    let camera = match VendorCamera::open(path) {
        Ok(camera) => Arc::new(camera),
        Err(error) => {
            append_message(page, &error.to_string());
            return;
        }
    };
    if let Ok(info) = camera.info() {
        let identity: Vec<_> = [info.model, info.serial, info.firmware]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect();
        if !identity.is_empty() {
            append_message(page, &identity.join(" · "));
            page.append(&gtk::Separator::new(Orientation::Horizontal));
        }
    }
    for (index, control) in CONTROLS.iter().enumerate() {
        if index > 0 {
            page.append(&gtk::Separator::new(Orientation::Horizontal));
        }
        append_control(page, &camera, control, status);
    }
}

enum Input {
    Menu(gtk::DropDown),
    Number(gtk::Entry),
}

impl Input {
    fn new(control: &VendorControl) -> Self {
        if control.range.is_some() {
            Self::Number(gtk::Entry::builder().width_chars(7).build())
        } else {
            let menu = gtk::DropDown::from_strings(control.options);
            menu.set_selected(gtk::INVALID_LIST_POSITION);
            Self::Menu(menu)
        }
    }

    fn widget(&self) -> gtk::Widget {
        match self {
            Self::Menu(menu) => menu.clone().upcast(),
            Self::Number(entry) => entry.clone().upcast(),
        }
    }

    fn value(&self) -> Result<i32, &'static str> {
        match self {
            Self::Menu(menu) => i32::try_from(menu.selected()).map_err(|_| "Select an option"),
            Self::Number(entry) => entry
                .text()
                .trim()
                .parse()
                .map_err(|_| "Enter a whole number"),
        }
    }

    fn show(&self, value: i32, control: &VendorControl) {
        match self {
            Self::Menu(menu) => {
                let value = if (0..control.options.len() as i32).contains(&value) {
                    value as u32
                } else {
                    gtk::INVALID_LIST_POSITION
                };
                menu.set_selected(value);
            }
            Self::Number(entry) => entry.set_text(&value.to_string()),
        }
    }
}

fn append_control(
    page: &gtk::Box,
    camera: &Arc<VendorCamera>,
    control: &'static VendorControl,
    status: &gtk::Label,
) {
    let row = gtk::Box::new(Orientation::Horizontal, 16);
    row.add_css_class("control-row");
    let labels = gtk::Box::new(Orientation::Vertical, 3);
    labels.set_hexpand(true);
    labels.set_valign(Align::Center);
    let title = gtk::Label::builder()
        .label(control.name)
        .xalign(0.0)
        .wrap(true)
        .build();
    title.add_css_class("control-title");
    let detail = gtk::Label::builder()
        .label(control.description)
        .xalign(0.0)
        .wrap(true)
        .build();
    detail.add_css_class("control-detail");
    labels.append(&title);
    labels.append(&detail);
    row.append(&labels);

    let input = Rc::new(Input::new(control));
    let widget = input.widget();
    widget.set_valign(Align::Center);
    crate::set_accessible_label(&widget, control.name);
    row.append(&widget);
    let apply = gtk::Button::with_label("Apply");
    apply.set_valign(Align::Center);
    crate::set_accessible_label(&apply, &format!("Apply {}", control.name));
    row.append(&apply);

    match camera.get(control.id) {
        Ok(value) => input.show(value, control),
        Err(error) => {
            detail.set_text(&format!("{} · {error}", control.description));
            widget.set_sensitive(false);
            apply.set_sensitive(false);
        }
    }

    let camera = Arc::clone(camera);
    let status = status.clone();
    apply.connect_clicked(move |apply| {
        let value = match input.value() {
            Ok(value) => value,
            Err(error) => {
                status.set_text(&format!("{} · {error}", control.name));
                status.add_css_class("error-status");
                return;
            }
        };
        apply.set_sensitive(false);
        input.widget().set_sensitive(false);
        status.set_text(&format!("Applying {}…", control.name));
        status.remove_css_class("error-status");
        let camera = Arc::clone(&camera);
        let pending = gtk::gio::spawn_blocking(move || {
            let _guard = WRITE_LOCK.lock().unwrap_or_else(|error| error.into_inner());
            camera.set(control.id, value).map(|()| {
                let mut current = camera.get(control.id);
                for _ in 0..2 {
                    if current.as_ref().is_ok_and(|current| *current == value) {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(100));
                    current = camera.get(control.id);
                }
                current
            })
        });
        let input = Rc::clone(&input);
        let apply = apply.downgrade();
        let status = status.clone();
        gtk::glib::spawn_future_local(async move {
            let result = pending.await;
            let Some(apply) = apply.upgrade().filter(|button| button.root().is_some()) else {
                return;
            };
            apply.set_sensitive(true);
            input.widget().set_sensitive(true);
            let (message, error) = match result {
                Ok(Ok(Ok(current))) => {
                    input.show(current, control);
                    if current == value {
                        ("applied".to_owned(), false)
                    } else {
                        ("The camera has yet to confirm this value".to_owned(), true)
                    }
                }
                Ok(Ok(Err(error))) => (format!("Write accepted, readback failed · {error}"), true),
                Ok(Err(error)) => (error.to_string(), true),
                Err(_) => ("Camera request failed".to_owned(), true),
            };
            status.set_text(&format!("{} · {message}", control.name));
            if error {
                status.add_css_class("error-status");
            } else {
                status.remove_css_class("error-status");
            }
        });
    });
    page.append(&row);
}
