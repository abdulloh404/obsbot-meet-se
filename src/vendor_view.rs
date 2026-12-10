use std::path::Path;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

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
    Number(gtk::SpinButton),
}

impl Input {
    fn new(control: &VendorControl) -> Self {
        if let Some((min, max)) = control.range {
            let spin = gtk::SpinButton::with_range(f64::from(min), f64::from(max), 1.0);
            spin.set_width_chars(7);
            Self::Number(spin)
        } else {
            let menu = gtk::DropDown::from_strings(control.options);
            menu.set_selected(gtk::INVALID_LIST_POSITION);
            Self::Menu(menu)
        }
    }

    fn widget(&self) -> gtk::Widget {
        match self {
            Self::Menu(menu) => menu.clone().upcast(),
            Self::Number(spin) => spin.clone().upcast(),
        }
    }

    fn value(&self) -> Option<i32> {
        match self {
            Self::Menu(menu) => i32::try_from(menu.selected()).ok(),
            Self::Number(spin) => {
                spin.update();
                Some(spin.value_as_int())
            }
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
            Self::Number(spin) => spin.set_value(f64::from(value)),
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
    widget.update_property(&[gtk::accessible::Property::Label(control.name)]);
    row.append(&widget);
    let apply = gtk::Button::with_label("Apply");
    apply.set_valign(Align::Center);
    apply.update_property(&[gtk::accessible::Property::Label(&format!(
        "Apply {}",
        control.name
    ))]);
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
        let Some(value) = input.value() else {
            status.set_text(&format!("{} · Select an option", control.name));
            status.add_css_class("error-status");
            return;
        };
        apply.set_sensitive(false);
        input.widget().set_sensitive(false);
        status.set_text(&format!("Applying {}…", control.name));
        status.remove_css_class("error-status");
        let camera = Arc::clone(&camera);
        let pending = gtk::gio::spawn_blocking(move || {
            let _guard = WRITE_LOCK.lock().unwrap_or_else(|error| error.into_inner());
            camera
                .set(control.id, value)
                .map(|()| camera.get(control.id))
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
                        ("The camera returned a different value".to_owned(), true)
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
