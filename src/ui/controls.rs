use std::cell::{Cell, RefCell};
use std::fmt::Write;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{Align, Orientation};

use crate::camera::{
    BITMASK, BOOLEAN, BUTTON, Camera, Control, DISABLED, GRABBED, INACTIVE, INTEGER, INTEGER_MENU,
    INTEGER64, MENU, READ_ONLY, STRING, Value, WRITE_ONLY,
};

use super::defaults::Defaults;
use super::settings::{report_action, set_row_subtitle};
use super::tab_actions::TabActions;

const UPDATE: u32 = 0x0008;
const EXECUTE_ON_WRITE: u32 = 0x0200;
const MOTION_COMMANDS: [u32; 8] = [
    0x009a_0904,
    0x009a_0905,
    0x009a_090b,
    0x009a_090e,
    0x009a_090f,
    0x009a_0912,
    0x009a_0920,
    0x009a_0921,
];
const MANUAL_MODES: [(u32, i64, &[u32]); 3] = [
    (0x0098_090c, 0, &[0x0098_090e, 0x0098_090f, 0x0098_091a]),
    (0x009a_0901, 1, &[0x009a_0902]),
    (0x009a_090c, 0, &[0x009a_090a]),
];

pub type CameraSlot = Rc<RefCell<Option<Camera>>>;

pub struct ControlRow {
    pub widget: adw::ActionRow,
    control: Control,
    label: String,
    editor: Editor,
    command: Option<gtk::Button>,
    displayed: RefCell<Option<Value>>,
    draft_error: RefCell<Option<String>>,
}

pub(super) struct ControlPreview {
    rows: Vec<ControlRow>,
    camera: CameraSlot,
    status: adw::ActionRow,
    actions: Rc<TabActions>,
    defaults: Rc<Defaults>,
    undo: RefCell<Vec<(usize, Value)>>,
    syncing: Cell<bool>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum EditorRefresh {
    FollowCamera,
    KeepInput,
    Restore,
}

enum Editor {
    Switch(gtk::Switch),
    Menu(gtk::DropDown, Vec<(i64, String)>),
    Scale(gtk::Scale),
    Number(gtk::Entry, bool),
    Text(gtk::Entry),
    Bytes(gtk::TextBuffer, gtk::ScrolledWindow),
    Action,
    Unavailable(String),
}

impl ControlRow {
    pub fn new(camera: &Camera, control: Control) -> Self {
        let label = friendly_name(control);
        let widget = adw::ActionRow::builder()
            .title(gtk::glib::markup_escape_text(&label))
            .build();

        let editor = Editor::new(camera, control);
        if let Some(input) = editor.widget() {
            input.set_valign(Align::Center);
            input.set_tooltip_text(Some(&label));
            widget.add_suffix(&input);
        }

        let command = (control.kind == BUTTON
            || control.flags & (WRITE_ONLY | EXECUTE_ON_WRITE) != 0
            || MOTION_COMMANDS.contains(&control.id))
        .then(|| {
            let button = gtk::Button::with_label("Run");
            button.set_valign(Align::Center);
            button.set_tooltip_text(Some("Run immediately · The command cannot be canceled"));
            widget.add_suffix(&button);
            button
        });
        widget.set_tooltip_text(Some(&metadata(control)));

        let row = Self {
            widget,
            control,
            label,
            editor,
            command,
            displayed: RefCell::new(None),
            draft_error: RefCell::new(None),
        };
        row.sync(camera, EditorRefresh::Restore);
        row
    }

    fn sync(&self, camera: &Camera, refresh: EditorRefresh) {
        if refresh == EditorRefresh::Restore {
            self.draft_error.replace(None);
        }
        let control = match camera.control(self.control.id) {
            Ok(control) => control,
            Err(error) => {
                if let Some(command) = &self.command {
                    command.set_sensitive(false);
                }
                if let Some(input) = self.editor.widget() {
                    input.set_sensitive(false);
                }
                set_row_subtitle(&self.widget, &format!("Control unavailable · {error}"));
                return;
            }
        };

        let current = control.readable().then(|| camera.get(control));
        let restorable =
            matches!(&current, Some(Ok(value)) if self.editor.supports(control, value));
        let writable = control.writable() && !matches!(self.editor, Editor::Unavailable(_));
        if let Some(command) = &self.command {
            command.set_visible(control.flags & READ_ONLY == 0);
            command.set_sensitive(writable);
        }
        if let Some(input) = self.editor.widget() {
            input.set_sensitive(writable && (self.command.is_some() || restorable));
        }

        if let Some(Ok(value)) = &current {
            let input_value = self.editor.value().ok();
            let pristine = self.draft_error.borrow().is_none()
                && input_value.as_ref() == self.displayed.borrow().as_ref();
            if refresh == EditorRefresh::Restore
                || (refresh == EditorRefresh::FollowCamera && pristine)
            {
                if input_value.as_ref() != Some(value) {
                    self.editor.show(value);
                }
                self.displayed.replace(self.editor.value().ok());
            } else if input_value.as_ref() == Some(value) {
                self.displayed.replace(input_value);
            }
        }

        let mut parts = Vec::new();
        if let Some(state) = control_state(control) {
            parts.push(state.to_owned());
        }
        match &current {
            Some(Ok(value)) => parts.push(format!("Current {}", self.editor.display(value))),
            Some(Err(error)) if control.flags & INACTIVE == 0 => {
                parts.push(format!("Read failed · {error}"))
            }
            _ => {}
        }
        if let Editor::Unavailable(error) = &self.editor {
            parts.push(error.clone());
        }
        if writable && self.command.is_none() && !restorable {
            parts.push("The current value cannot be restored".into());
        }
        if let Some(error) = self.draft_error.borrow().as_ref() {
            parts.push(error.clone());
        }
        set_row_subtitle(&self.widget, &parts.join(" · "));
    }
}

impl ControlPreview {
    pub(super) fn connect(
        rows: Vec<ControlRow>,
        camera: &CameraSlot,
        status: &adw::ActionRow,
        actions: Rc<TabActions>,
        defaults: Rc<Defaults>,
    ) -> Rc<Self> {
        let preview = Rc::new(Self {
            rows,
            camera: Rc::clone(camera),
            status: status.clone(),
            actions,
            defaults,
            undo: RefCell::new(Vec::new()),
            syncing: Cell::new(false),
        });

        for (index, row) in preview.rows.iter().enumerate() {
            let controller = Rc::downgrade(&preview);
            if let Some(button) = &row.command {
                button.connect_clicked(move |_| {
                    if let Some(preview) = controller.upgrade() {
                        preview.run_command(index);
                    }
                });
            } else {
                row.editor.connect_changed(move || {
                    if let Some(preview) = controller.upgrade() {
                        preview.preview_edit(index);
                    }
                });
            }
        }

        for (button, handler) in [
            (&preview.actions.apply, Self::accept as fn(&Self)),
            (&preview.actions.cancel, Self::cancel),
            (&preview.actions.reset, Self::reset_defaults),
        ] {
            let controller = Rc::downgrade(&preview);
            button.connect_clicked(move |_| {
                if let Some(preview) = controller.upgrade() {
                    handler(&preview);
                }
            });
        }

        preview.actions.set_reset_available(
            preview
                .rows
                .iter()
                .any(|row| row.command.is_none() && preview.defaults.get(row.control.id).is_some()),
        );
        preview.update_actions();
        preview
    }

    pub(super) fn refresh(&self) {
        if let Some(camera) = self.camera.borrow().as_ref() {
            self.refresh_rows(camera, EditorRefresh::FollowCamera);
        }
    }

    fn is_dirty(&self) -> bool {
        !self.undo.borrow().is_empty()
            || self
                .rows
                .iter()
                .any(|row| row.draft_error.borrow().is_some())
    }

    fn update_actions(&self) {
        self.actions.update(self.is_dirty(), false);
    }

    fn preview_edit(&self, index: usize) {
        if self.syncing.get() {
            return;
        }
        let camera = self.camera.borrow();
        let Some(camera) = camera.as_ref() else {
            return;
        };
        let row = &self.rows[index];
        let result = row
            .editor
            .value()
            .and_then(|value| self.write_preview(camera, index, value));
        let refresh = if result.is_err() || row.editor.is_text_input() {
            EditorRefresh::KeepInput
        } else {
            EditorRefresh::Restore
        };
        let dependent_controls_changed =
            row.control.flags & UPDATE != 0 || is_mode_control(row.control.id);
        row.draft_error.replace(result.err());

        self.syncing.set(true);
        row.sync(camera, refresh);
        if dependent_controls_changed {
            for (other_index, other) in self.rows.iter().enumerate() {
                if other_index != index {
                    other.sync(camera, EditorRefresh::FollowCamera);
                }
            }
        }
        self.syncing.set(false);
        if row.draft_error.borrow().is_none() && !self.undo.borrow().is_empty() {
            set_row_subtitle(
                &self.status,
                "Preview active · Apply to keep or Cancel to restore",
            );
        }
        self.update_actions();
    }

    fn write_preview(&self, camera: &Camera, index: usize, value: Value) -> Result<(), String> {
        let row = &self.rows[index];
        let control = camera
            .control(row.control.id)
            .map_err(|error| error.to_string())?;
        if !row.editor.supports(control, &value) {
            return Err(row.editor.range_hint(control));
        }
        let previous = camera.get(control).map_err(|error| error.to_string())?;
        if previous == value {
            return Ok(());
        }
        if !control.writable() {
            return Err("This control is currently locked by the camera".into());
        }
        if !row.editor.supports(control, &previous) {
            return Err("The current value cannot be restored".into());
        }

        let result = camera.set(control, value.clone());
        let readback = camera.get(control);
        if result.is_ok() || readback.as_ref().map_or(true, |actual| actual != &previous) {
            let mut undo = self.undo.borrow_mut();
            if undo
                .last()
                .is_none_or(|(last_index, _)| *last_index != index)
            {
                undo.push((index, previous));
            }
        }
        result.map_err(|error| error.to_string())?;
        match readback {
            Ok(actual) if actual == value => Ok(()),
            Ok(actual) => Err(format!(
                "The camera reported {}",
                row.editor.display(&actual)
            )),
            Err(error) => Err(format!("Could not confirm the new value · {error}")),
        }
    }

    fn run_command(&self, index: usize) {
        if self.is_dirty() {
            report_action(
                &self.status,
                "Apply or cancel changes before running a camera command",
            );
            return;
        }
        let camera = self.camera.borrow();
        let Some(camera) = camera.as_ref() else {
            return;
        };
        let row = &self.rows[index];
        let result = row.editor.value().and_then(|value| {
            camera
                .set(row.control, value)
                .map_err(|error| error.to_string())
        });
        match result {
            Ok(()) => {
                self.refresh_rows(camera, EditorRefresh::FollowCamera);
                report_action(&self.status, &format!("{} · Command accepted", row.label));
            }
            Err(error) => report_action(&self.status, &format!("{} · {error}", row.label)),
        }
    }

    fn accept(&self) {
        if let Some(row) = self
            .rows
            .iter()
            .find(|row| row.draft_error.borrow().is_some())
        {
            report_action(
                &self.status,
                &format!("Correct or cancel the edit to {}", row.label),
            );
            return;
        }
        let camera = self.camera.borrow();
        let Some(camera) = camera.as_ref() else {
            return;
        };
        self.undo.borrow_mut().clear();
        self.refresh_rows(camera, EditorRefresh::Restore);
        self.update_actions();
        report_action(&self.status, "Camera settings applied");
    }

    fn cancel(&self) {
        let camera = self.camera.borrow();
        let Some(camera) = camera.as_ref() else {
            return;
        };
        let mut undo = self.undo.borrow_mut();
        let mut failure = None;
        while let Some((index, previous)) = undo.last() {
            let row = &self.rows[*index];
            let restore = (|| {
                let control = camera.control(row.control.id)?;
                if camera.get(control).is_ok_and(|actual| &actual == previous) {
                    return Ok(());
                }
                camera.set(control, previous.clone())?;
                if camera.get(control)? != *previous {
                    return Err(std::io::Error::other(
                        "The camera reported a different value",
                    ));
                }
                Ok(())
            })();
            if let Err(error) = restore {
                failure = Some(format!("Could not restore {} · {error}", row.label));
                break;
            }
            undo.pop();
        }
        drop(undo);
        self.refresh_rows(camera, EditorRefresh::Restore);
        self.update_actions();
        report_action(
            &self.status,
            failure.as_deref().unwrap_or("Camera changes canceled"),
        );
    }

    fn reset_defaults(&self) {
        let camera = self.camera.borrow();
        let Some(camera) = camera.as_ref() else {
            return;
        };
        let mut skipped = self.unlock_defaults(camera);
        let mut reset = 0;
        for modes in [false, true] {
            for (index, row) in self.rows.iter().enumerate() {
                let Some(default) = self.defaults.get(row.control.id) else {
                    continue;
                };
                if is_mode_control(row.control.id) != modes {
                    continue;
                }
                let result = if row.command.is_some() {
                    Err("Camera command".into())
                } else {
                    self.write_preview(camera, index, Value::Number(default))
                };
                match result {
                    Ok(()) => reset += 1,
                    Err(error) => skipped.push(format!("{} ({error})", row.label)),
                }
            }
        }
        self.refresh_rows(camera, EditorRefresh::Restore);
        self.update_actions();
        let mut message = format!("{reset} defaults previewed");
        if !skipped.is_empty() {
            let _ = write!(message, " · Skipped {}", skipped.join(", "));
        }
        report_action(&self.status, &message);
    }

    fn unlock_defaults(&self, camera: &Camera) -> Vec<String> {
        let mut skipped = Vec::new();
        for (mode_id, manual, dependents) in MANUAL_MODES {
            let Some((index, mode)) = self
                .rows
                .iter()
                .enumerate()
                .find(|(_, row)| row.control.id == mode_id)
            else {
                continue;
            };
            let Some(default) = self.defaults.get(mode_id) else {
                continue;
            };
            let Ok(control) = camera.control(mode_id) else {
                continue;
            };
            if !mode.editor.supports(control, &Value::Number(default)) {
                continue;
            }
            let locked = self.rows.iter().any(|row| {
                if !dependents.contains(&row.control.id) {
                    return false;
                }
                let Some(default) = self.defaults.get(row.control.id) else {
                    return false;
                };
                camera.control(row.control.id).is_ok_and(|control| {
                    control.flags & INACTIVE != 0
                        && !camera
                            .get(control)
                            .is_ok_and(|value| value == Value::Number(default))
                })
            });
            if locked && let Err(error) = self.write_preview(camera, index, Value::Number(manual)) {
                skipped.push(format!("{} manual mode ({error})", mode.label));
            }
        }
        skipped
    }

    fn refresh_rows(&self, camera: &Camera, refresh: EditorRefresh) {
        self.syncing.set(true);
        for row in &self.rows {
            row.sync(camera, refresh);
        }
        self.syncing.set(false);
    }
}

impl Editor {
    fn new(camera: &Camera, control: Control) -> Self {
        if control.kind == STRING {
            return Self::Text(gtk::Entry::builder().width_chars(20).build());
        }
        if control.is_payload() {
            let view = gtk::TextView::builder()
                .monospace(true)
                .wrap_mode(gtk::WrapMode::Char)
                .build();
            let scroll = gtk::ScrolledWindow::builder()
                .min_content_width(180)
                .min_content_height(48)
                .hscrollbar_policy(gtk::PolicyType::Never)
                .child(&view)
                .build();
            return Self::Bytes(view.buffer(), scroll);
        }
        match control.kind {
            BOOLEAN => Self::Switch(gtk::Switch::new()),
            MENU | INTEGER_MENU => match camera.menu(control) {
                Ok(options) if !options.is_empty() => {
                    let labels: Vec<_> = options.iter().map(|(_, label)| label.as_str()).collect();
                    let menu = gtk::DropDown::from_strings(&labels);
                    menu.set_selected(gtk::INVALID_LIST_POSITION);
                    Self::Menu(menu, options)
                }
                Ok(_) => Self::Unavailable("No options reported by the camera".into()),
                Err(error) => Self::Unavailable(error.to_string()),
            },
            INTEGER
                if control.min < control.max
                    && control.min >= 0
                    && control.max <= 255
                    && control.step == 1
                    && camera.get(control).is_ok_and(|value| {
                        matches!(value, Value::Number(value)
                    if (control.min..=control.max).contains(&value))
                    }) =>
            {
                let scale = gtk::Scale::with_range(
                    Orientation::Horizontal,
                    control.min as f64,
                    control.max as f64,
                    control.step.max(1) as f64,
                );
                scale.set_width_request(260);
                scale.set_digits(0);
                scale.set_draw_value(true);
                Self::Scale(scale)
            }
            INTEGER | INTEGER64 | BITMASK => Self::Number(
                gtk::Entry::builder().width_chars(12).build(),
                control.kind == BITMASK,
            ),
            BUTTON => Self::Action,
            _ => Self::Number(gtk::Entry::builder().width_chars(12).build(), false),
        }
    }

    fn widget(&self) -> Option<gtk::Widget> {
        Some(match self {
            Self::Switch(widget) => widget.clone().upcast(),
            Self::Menu(widget, _) => widget.clone().upcast(),
            Self::Scale(widget) => widget.clone().upcast(),
            Self::Number(widget, _) | Self::Text(widget) => widget.clone().upcast(),
            Self::Bytes(_, widget) => widget.clone().upcast(),
            Self::Action | Self::Unavailable(_) => return None,
        })
    }

    fn connect_changed(&self, changed: impl Fn() + 'static) {
        match self {
            Self::Switch(widget) => {
                widget.connect_active_notify(move |_| changed());
            }
            Self::Menu(widget, _) => {
                widget.connect_selected_notify(move |_| changed());
            }
            Self::Scale(widget) => {
                widget.connect_value_changed(move |_| changed());
            }
            Self::Number(widget, _) | Self::Text(widget) => {
                widget.connect_changed(move |_| changed());
            }
            Self::Bytes(buffer, _) => {
                buffer.connect_changed(move |_| changed());
            }
            Self::Action | Self::Unavailable(_) => {}
        }
    }

    fn is_text_input(&self) -> bool {
        matches!(self, Self::Number(..) | Self::Text(..) | Self::Bytes(..))
    }

    fn supports(&self, control: Control, value: &Value) -> bool {
        match (self, value) {
            (Self::Switch(_), Value::Number(value)) => (0..=1).contains(value),
            (Self::Menu(_, choices), Value::Number(value)) => {
                choices.iter().any(|(index, _)| index == value)
            }
            (Self::Number(_, true), Value::Number(value)) => {
                *value >= 0 && value & !control.max == 0
            }
            (Self::Scale(_) | Self::Number(_, false), Value::Number(value)) => {
                !matches!(control.kind, INTEGER | INTEGER64)
                    || (control.min..=control.max).contains(value)
                        && (i128::from(*value) - i128::from(control.min))
                            % i128::from(control.step.max(1))
                            == 0
            }
            (Self::Text(_), Value::Text(value)) => {
                let len = value.len() as i128;
                (i128::from(control.min)..=i128::from(control.max)).contains(&len)
                    && (len - i128::from(control.min)) % i128::from(control.step.max(1)) == 0
            }
            (Self::Bytes(..), Value::Bytes(_)) => true,
            _ => false,
        }
    }

    fn range_hint(&self, control: Control) -> String {
        match self {
            Self::Switch(_) => "Use 0 or 1".into(),
            Self::Menu(_, _) => "Value is not listed by the camera".into(),
            Self::Number(_, true) => format!("Use bits within mask {:#x}", control.max),
            Self::Scale(_) | Self::Number(_, false) => format!(
                "Use a value from {} to {} in steps of {}",
                control.min,
                control.max,
                control.step.max(1)
            ),
            Self::Text(_) => format!(
                "Use {} to {} bytes in steps of {}",
                control.min,
                control.max,
                control.step.max(1)
            ),
            Self::Bytes(..) => control.payload_hint(),
            Self::Unavailable(error) => error.clone(),
            Self::Action => "Camera command".into(),
        }
    }

    fn show(&self, value: &Value) {
        match (self, value) {
            (Self::Switch(widget), Value::Number(value)) => widget.set_active(*value != 0),
            (Self::Menu(widget, options), Value::Number(value)) => {
                let position = options.iter().position(|(index, _)| index == value);
                widget.set_selected(position.map_or(gtk::INVALID_LIST_POSITION, |i| i as u32));
            }
            (Self::Scale(widget), Value::Number(value)) => widget.set_value(*value as f64),
            (Self::Number(widget, _), Value::Number(_)) => widget.set_text(&self.display(value)),
            (Self::Text(widget), Value::Text(value)) => widget.set_text(value),
            (Self::Bytes(buffer, _), Value::Bytes(bytes)) => {
                let mut text = String::with_capacity(bytes.len().saturating_mul(3));
                for (index, byte) in bytes.iter().enumerate() {
                    if index > 0 {
                        text.push(' ');
                    }
                    let _ = write!(text, "{byte:02x}");
                }
                buffer.set_text(&text);
            }
            _ => {}
        }
    }

    fn value(&self) -> Result<Value, String> {
        match self {
            Self::Switch(widget) => Ok(Value::Number(if widget.is_active() { 1 } else { 0 })),
            Self::Menu(widget, options) => options
                .get(widget.selected() as usize)
                .map(|(value, _)| Value::Number(*value))
                .ok_or_else(|| "Select an option".into()),
            Self::Scale(widget) => Ok(Value::Number(widget.value() as i64)),
            Self::Number(widget, hex) => {
                let text = widget.text();
                let text = text.trim();
                let value = match text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
                    Some(text) if *hex => i64::from_str_radix(text, 16),
                    _ => text.parse::<i64>(),
                };
                value.map(Value::Number).map_err(|_| {
                    if *hex {
                        "Enter a decimal or hexadecimal mask"
                    } else {
                        "Enter a whole number"
                    }
                    .into()
                })
            }
            Self::Text(widget) => Ok(Value::Text(widget.text().into())),
            Self::Bytes(buffer, _) => {
                let text = buffer.text(&buffer.start_iter(), &buffer.end_iter(), false);
                let digits: Vec<_> = text
                    .bytes()
                    .filter(|byte| !byte.is_ascii_whitespace())
                    .collect();
                let bytes = digits
                    .chunks(2)
                    .map(|pair| {
                        std::str::from_utf8(pair)
                            .ok()
                            .filter(|text| text.len() == 2)
                            .and_then(|text| u8::from_str_radix(text, 16).ok())
                            .ok_or_else(|| "Enter pairs of hexadecimal digits".to_owned())
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(Value::Bytes(bytes))
            }
            Self::Action => Ok(Value::Number(0)),
            Self::Unavailable(error) => Err(error.clone()),
        }
    }

    fn display(&self, value: &Value) -> String {
        match value {
            Value::Number(value) => match self {
                Self::Switch(_) => {
                    if *value == 0 {
                        "off".into()
                    } else {
                        "on".into()
                    }
                }
                Self::Menu(_, items) => items
                    .iter()
                    .find(|(id, _)| id == value)
                    .map_or_else(|| value.to_string(), |(_, name)| name.clone()),
                Self::Number(_, true) => format!("{value:#x}"),
                _ => value.to_string(),
            },
            Value::Text(value) => format!("‘{value}’"),
            Value::Bytes(bytes) => format!("{} bytes", bytes.len()),
        }
    }
}

fn is_mode_control(id: u32) -> bool {
    MANUAL_MODES.iter().any(|(mode_id, _, _)| *mode_id == id)
}

fn control_state(control: Control) -> Option<&'static str> {
    match control.flags {
        flags if flags & DISABLED != 0 => Some("Disabled by the driver"),
        flags if flags & READ_ONLY != 0 => Some("Read only"),
        flags if flags & INACTIVE != 0 => Some("Inactive in the current mode"),
        flags if flags & GRABBED != 0 => Some("Locked by the camera"),
        flags if flags & WRITE_ONLY != 0 => Some("Write only"),
        _ => None,
    }
}

pub fn friendly_name(control: Control) -> String {
    let name = control.name();
    match name.as_str() {
        "Exposure, Auto" => "Exposure mode".into(),
        "Exposure Time, Absolute" => "Exposure time".into(),
        "White Balance, Automatic" => "Automatic white balance".into(),
        "Focus, Auto" | "Focus, Automatic Continuous" => "Continuous autofocus".into(),
        _ => name,
    }
}

fn metadata(control: Control) -> String {
    let id = format!("{} · {:#010x}", control.name(), control.id);
    let limits = match control.kind {
        STRING => format!(
            "{}–{} bytes · step {}",
            control.min,
            control.max,
            control.step.max(1)
        ),
        _ if control.is_payload() => control.payload_hint(),
        INTEGER | INTEGER64 => format!(
            "{}–{} · step {} · default {}",
            control.min,
            control.max,
            control.step.max(1),
            control.default_value
        ),
        BITMASK => format!(
            "Mask {:#x} · default {:#x}",
            control.max, control.default_value
        ),
        BOOLEAN | MENU | INTEGER_MENU => format!("Default {}", control.default_value),
        _ => return id,
    };
    format!("{id}\n{limits}")
}
