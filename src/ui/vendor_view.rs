use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::path::Path;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use adw::prelude::*;
use gtk::{Align, glib};

use super::settings::{SettingsPage, report_action, set_row_subtitle};
use super::tab_actions::TabActions;
use crate::obsbot::{CONTROLS, VendorCamera, VendorControl, VendorControlId};

static WRITE_LOCK: Mutex<()> = Mutex::new(());

pub(super) fn load(
    page: &SettingsPage,
    path: &Path,
    status: &adw::ActionRow,
    actions: Rc<TabActions>,
) -> Option<Rc<VendorPreview>> {
    let camera = match VendorCamera::open(path) {
        Ok(camera) => Arc::new(camera),
        Err(error) => {
            let group = page.add_section("OBSBOT features");
            let row = adw::ActionRow::builder()
                .title(glib::markup_escape_text(&error.to_string()))
                .build();
            group.add(&row);
            return None;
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
    let rows = CONTROLS
        .iter()
        .map(|control| {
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
                VendorControlId::Sleep
                | VendorControlId::AutoSleep
                | VendorControlId::StatusLight => &power,
            };
            VendorRow::new(group, &camera, control)
        })
        .collect();

    let preview = Rc::new(VendorPreview {
        camera,
        rows,
        status: status.clone(),
        actions,
        waiting: RefCell::new(VecDeque::new()),
        undo: RefCell::new(Vec::new()),
        working: Cell::new(false),
        updating: Cell::new(false),
    });
    preview.connect();
    Some(preview)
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

    fn value(&self) -> Option<i32> {
        match self {
            Self::Menu(menu) => i32::try_from(menu.selected()).ok(),
            Self::Number(entry) => entry.text().trim().parse().ok(),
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

struct VendorRow {
    control: &'static VendorControl,
    widget: adw::ActionRow,
    input: Input,
    current: Cell<Option<i32>>,
    delay: RefCell<Option<glib::SourceId>>,
}

impl VendorRow {
    fn new(
        group: &adw::PreferencesGroup,
        camera: &VendorCamera,
        control: &'static VendorControl,
    ) -> Self {
        let widget = adw::ActionRow::builder()
            .title(glib::markup_escape_text(control.name))
            .build();
        let input = Input::new(control);
        let editor = input.widget();
        editor.set_valign(Align::Center);
        editor.set_tooltip_text(Some(control.name));
        widget.add_suffix(&editor);
        group.add(&widget);

        set_row_subtitle(&widget, control.description);
        let current = match camera.get(control.id) {
            Ok(value) => {
                input.show(value, control);
                if !accepts(control, value) {
                    let message = format!("Current value {value} cannot be restored");
                    set_row_subtitle(&widget, &message);
                }
                Some(value)
            }
            Err(error) => {
                set_row_subtitle(&widget, &format!("{} · {error}", control.description));
                None
            }
        };
        editor.set_sensitive(current.is_some_and(|value| accepts(control, value)));

        Self {
            control,
            widget,
            input,
            current: Cell::new(current),
            delay: RefCell::new(None),
        }
    }

    fn invalid_draft(&self) -> Option<i32> {
        let current = self
            .current
            .get()
            .filter(|value| accepts(self.control, *value))?;
        (self.control.range.is_some()
            && self
                .input
                .value()
                .is_none_or(|value| !accepts(self.control, value)))
        .then_some(current)
    }
}

impl Drop for VendorRow {
    fn drop(&mut self) {
        if let Some(delay) = self.delay.get_mut().take() {
            delay.remove();
        }
    }
}

#[derive(Clone, Copy)]
struct Change {
    index: usize,
    value: i32,
}

pub(super) struct VendorPreview {
    camera: Arc<VendorCamera>,
    rows: Vec<VendorRow>,
    status: adw::ActionRow,
    actions: Rc<TabActions>,
    waiting: RefCell<VecDeque<Change>>,
    undo: RefCell<Vec<Change>>,
    working: Cell<bool>,
    updating: Cell<bool>,
}

impl VendorPreview {
    fn connect(self: &Rc<Self>) {
        for (index, row) in self.rows.iter().enumerate() {
            let preview = Rc::downgrade(self);
            match &row.input {
                Input::Menu(menu) => menu.connect_selected_notify(move |_| {
                    if let Some(preview) = preview.upgrade() {
                        preview.edit(index);
                    }
                }),
                Input::Number(entry) => entry.connect_changed(move |_| {
                    if let Some(preview) = preview.upgrade() {
                        preview.edit(index);
                    }
                }),
            };
        }

        let preview = Rc::downgrade(self);
        self.actions.apply.connect_clicked(move |_| {
            if let Some(preview) = preview.upgrade() {
                preview.apply();
            }
        });
        let preview = Rc::downgrade(self);
        self.actions.cancel.connect_clicked(move |_| {
            if let Some(preview) = preview.upgrade() {
                preview.cancel();
            }
        });
        self.update_actions();
    }

    fn edit(self: &Rc<Self>, index: usize) {
        let row = &self.rows[index];
        if self.updating.get() || !row.input.widget().is_sensitive() {
            return;
        }
        if let Some(delay) = row.delay.borrow_mut().take() {
            delay.remove();
        }
        self.waiting
            .borrow_mut()
            .retain(|change| change.index != index);

        let Some(value) = row
            .input
            .value()
            .filter(|value| accepts(row.control, *value))
        else {
            if let Some((min, max)) = row.control.range {
                let message = format!("Enter a whole number from {min} to {max}");
                set_row_subtitle(&row.widget, &message);
            }
            self.update_actions();
            return;
        };

        set_row_subtitle(&row.widget, row.control.description);
        let change = Change { index, value };
        if matches!(&row.input, Input::Number(_)) {
            let preview = Rc::downgrade(self);
            let delay = glib::timeout_add_local_once(Duration::from_millis(180), move || {
                if let Some(preview) = preview.upgrade() {
                    preview.rows[index].delay.borrow_mut().take();
                    preview.enqueue(change);
                }
            });
            row.delay.replace(Some(delay));
            self.update_actions();
        } else {
            self.enqueue(change);
        }
    }

    fn enqueue(self: &Rc<Self>, change: Change) {
        self.waiting.borrow_mut().push_back(change);
        self.start_next();
    }

    fn start_next(self: &Rc<Self>) {
        if self.working.get() {
            self.update_actions();
            return;
        }
        let next = self.waiting.borrow_mut().pop_front();
        let Some(change) = next else {
            self.update_actions();
            return;
        };
        self.working.set(true);
        self.update_actions();

        let camera = Arc::clone(&self.camera);
        let control = self.rows[change.index].control;
        let task = gtk::gio::spawn_blocking(move || {
            let _guard = WRITE_LOCK.lock().unwrap_or_else(|error| error.into_inner());
            let before = camera.get(control.id).map_err(|error| error.to_string())?;
            if !accepts(control, before) {
                return Err(format!("Current value {before} cannot be restored"));
            }
            if before == change.value {
                return Ok((
                    None,
                    WriteResult {
                        actual: Some(before),
                        error: None,
                    },
                ));
            }
            Ok((
                Some(before),
                write_and_read(&camera, control.id, change.value),
            ))
        });

        let preview = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let result = task.await;
            let Some(preview) = preview.upgrade() else {
                return;
            };
            let row = &preview.rows[change.index];
            let mut current = row.current.get();
            let error = match result {
                Ok(Ok((before, report))) => {
                    if let Some(before) = before {
                        preview.record_undo(Change {
                            index: change.index,
                            value: before,
                        });
                    }
                    current = report.actual.or(before).or(current);
                    report.error
                }
                Ok(Err(error)) => Some(error),
                Err(_) => Some("Camera request failed".to_owned()),
            };
            row.current.set(current);
            if let Some(current) = current
                && row.input.value() == Some(change.value)
                && row.delay.borrow().is_none()
                && !preview
                    .waiting
                    .borrow()
                    .iter()
                    .any(|queued| queued.index == change.index)
            {
                preview.show_value(row, current);
            }
            if let Some(error) = error {
                report_action(&preview.status, &format!("{} · {error}", row.control.name));
            }
            preview.working.set(false);
            preview.start_next();
        });
    }

    fn record_undo(&self, change: Change) {
        let mut undo = self.undo.borrow_mut();
        if undo
            .last()
            .is_none_or(|previous| previous.index != change.index)
        {
            undo.push(change);
        }
    }

    fn show_value(&self, row: &VendorRow, value: i32) {
        if row.input.value() != Some(value) {
            self.updating.set(true);
            row.input.show(value, row.control);
            self.updating.set(false);
        }
        if accepts(row.control, value) {
            set_row_subtitle(&row.widget, row.control.description);
        } else {
            set_row_subtitle(
                &row.widget,
                &format!("Current value {value} cannot be restored"),
            );
        }
        row.input
            .widget()
            .set_sensitive(accepts(row.control, value));
    }

    fn apply(&self) {
        if self.busy() || !self.dirty() {
            return;
        }
        if let Some(row) = self.rows.iter().find(|row| row.invalid_draft().is_some()) {
            row.input.widget().grab_focus();
            report_action(
                &self.status,
                &format!("{} · Enter a valid value before applying", row.control.name),
            );
            return;
        }
        self.undo.borrow_mut().clear();
        for row in &self.rows {
            if let Some(value) = row.current.get() {
                self.show_value(row, value);
            }
        }
        self.update_actions();
        report_action(&self.status, "OBSBOT changes accepted");
    }

    fn cancel(self: &Rc<Self>) {
        if self.busy() || !self.dirty() {
            return;
        }
        if self.undo.borrow().is_empty() {
            for row in &self.rows {
                if let Some(value) = row.invalid_draft() {
                    self.show_value(row, value);
                }
            }
            self.update_actions();
            report_action(&self.status, "OBSBOT edits discarded");
            return;
        }
        self.working.set(true);
        self.update_actions();
        for row in &self.rows {
            row.input.widget().set_sensitive(false);
        }
        set_row_subtitle(&self.status, "Restoring OBSBOT settings…");

        let pending: Vec<_> = self
            .undo
            .borrow()
            .iter()
            .rev()
            .map(|change| (*change, self.rows[change.index].control.id))
            .collect();
        let camera = Arc::clone(&self.camera);
        let task = gtk::gio::spawn_blocking(move || {
            let _guard = WRITE_LOCK.lock().unwrap_or_else(|error| error.into_inner());
            let mut restored = Vec::new();
            for (change, id) in pending {
                let result = write_and_read(&camera, id, change.value);
                if result.actual != Some(change.value) {
                    return (restored, Some((change.index, result)));
                }
                restored.push(change);
            }
            (restored, None)
        });

        let preview = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let result = task.await;
            let Some(preview) = preview.upgrade() else {
                return;
            };
            let message = match result {
                Ok((restored, failure)) => {
                    for change in restored {
                        preview.undo.borrow_mut().pop();
                        preview.rows[change.index].current.set(Some(change.value));
                    }
                    if let Some((index, result)) = failure {
                        let row = &preview.rows[index];
                        if let Some(actual) = result.actual {
                            row.current.set(Some(actual));
                        }
                        format!(
                            "{} · Could not restore: {}",
                            row.control.name,
                            result
                                .error
                                .as_deref()
                                .unwrap_or("The camera returned a different value")
                        )
                    } else {
                        "Previous OBSBOT settings restored".to_owned()
                    }
                }
                Err(_) => "Could not restore OBSBOT settings".to_owned(),
            };
            for row in &preview.rows {
                if let Some(value) = row.current.get() {
                    preview.show_value(row, value);
                }
            }
            preview.working.set(false);
            preview.update_actions();
            report_action(&preview.status, &message);
        });
    }

    fn busy(&self) -> bool {
        self.working.get()
            || !self.waiting.borrow().is_empty()
            || self.rows.iter().any(|row| row.delay.borrow().is_some())
    }

    fn dirty(&self) -> bool {
        !self.undo.borrow().is_empty() || self.rows.iter().any(|row| row.invalid_draft().is_some())
    }

    fn update_actions(&self) {
        self.actions.update(self.dirty(), self.busy());
    }
}

fn accepts(control: &VendorControl, value: i32) -> bool {
    match control.range {
        Some((min, max)) => (min..=max).contains(&value),
        None => value >= 0 && (value as usize) < control.options.len(),
    }
}

struct WriteResult {
    actual: Option<i32>,
    error: Option<String>,
}

fn write_and_read(camera: &VendorCamera, id: VendorControlId, value: i32) -> WriteResult {
    let error = camera.set(id, value).err().map(|error| error.to_string());
    let mut current = camera.get(id);
    for _ in 0..2 {
        if current.as_ref().is_ok_and(|actual| *actual == value) {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
        current = camera.get(id);
    }
    match current {
        Ok(actual) => WriteResult {
            actual: Some(actual),
            error: error.or_else(|| {
                (actual != value).then(|| "The camera returned a different value".to_owned())
            }),
        },
        Err(readback) => WriteResult {
            actual: None,
            error: Some(
                error.unwrap_or_else(|| format!("Could not confirm the camera value: {readback}")),
            ),
        },
    }
}
