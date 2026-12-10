use std::path::Path;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use adw::prelude::*;
use gtk::{Align, glib};

use super::settings::{SettingsPage, report_action, set_row_subtitle};
use crate::obsbot::{CONTROLS, VendorCamera, VendorControl, VendorControlId};

static WRITE_LOCK: Mutex<()> = Mutex::new(());

pub(super) fn load(page: &SettingsPage, path: &Path, status: &adw::ActionRow) {
    let camera = match VendorCamera::open(path) {
        Ok(camera) => Arc::new(camera),
        Err(error) => {
            let group = page.add_section("OBSBOT features");
            let row = adw::ActionRow::builder()
                .title(glib::markup_escape_text(&error.to_string()))
                .build();
            group.add(&row);
            return;
        }
    };
    if let Ok(info) = camera.info()
        && (!info.serial.is_empty() || !info.firmware.is_empty())
    {
        let identity: Vec<_> = [info.model, info.serial, info.firmware]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect();
        let group = page.add_section("Device information");
        let row = adw::ActionRow::builder()
            .title(glib::markup_escape_text(&identity.join(" · ")))
            .build();
        group.add(&row);
    }

    let framing = page.add_section("Framing");
    let image = page.add_section("Image");
    let gestures = page.add_section("Gestures");
    let microphone = page.add_section("Microphone");
    let power = page.add_section("Power & status light");
    for control in CONTROLS {
        let group = match control.id {
            VendorControlId::AutoFraming | VendorControlId::FieldOfView => &framing,
            VendorControlId::Hdr
            | VendorControlId::FaceExposure
            | VendorControlId::FaceFocus
            | VendorControlId::Mirror => &image,
            VendorControlId::GestureFraming
            | VendorControlId::GestureFramingStyle
            | VendorControlId::GestureZoom
            | VendorControlId::GestureZoomRatio => &gestures,
            VendorControlId::NoiseReduction
            | VendorControlId::MicrophoneAutoGain
            | VendorControlId::MicrophoneDistance
            | VendorControlId::MicrophoneInSleep => &microphone,
            VendorControlId::Sleep | VendorControlId::AutoSleep | VendorControlId::StatusLight => {
                &power
            }
        };
        append_control(group, &camera, control, status);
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
    group: &adw::PreferencesGroup,
    camera: &Arc<VendorCamera>,
    control: &'static VendorControl,
    status: &adw::ActionRow,
) {
    let row = adw::ActionRow::builder()
        .title(glib::markup_escape_text(control.name))
        .build();
    set_row_subtitle(&row, control.description);

    let input = Rc::new(Input::new(control));
    let widget = input.widget();
    widget.set_valign(Align::Center);
    row.add_suffix(&widget);
    let apply = gtk::Button::builder()
        .label("Apply")
        .valign(Align::Center)
        .build();
    row.add_suffix(&apply);

    match camera.get(control.id) {
        Ok(value) => input.show(value, control),
        Err(error) => {
            set_row_subtitle(&row, &format!("{} · {error}", control.description));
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
                report_action(&status, &format!("{} · {error}", control.name));
                return;
            }
        };
        apply.set_sensitive(false);
        input.widget().set_sensitive(false);
        set_row_subtitle(&status, &format!("Applying {}…", control.name));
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
            let message = match result {
                Ok(Ok(Ok(current))) => {
                    input.show(current, control);
                    if current == value {
                        "applied".to_owned()
                    } else {
                        "The camera has yet to confirm this value".to_owned()
                    }
                }
                Ok(Ok(Err(error))) => format!("Write accepted, readback failed · {error}"),
                Ok(Err(error)) => error.to_string(),
                Err(_) => "Camera request failed".to_owned(),
            };
            report_action(&status, &format!("{} · {message}", control.name));
        });
    });
    group.add(&row);
}
