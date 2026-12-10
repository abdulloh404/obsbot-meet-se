use std::cell::RefCell;
use std::fmt::Write;
use std::rc::Rc;

use gtk::prelude::*;
use gtk::{Align, Orientation};

use crate::camera::{
    BITMASK, BOOLEAN, BUTTON, Camera, Control, DISABLED, GRABBED, INACTIVE, INTEGER, INTEGER_MENU,
    INTEGER64, MENU, READ_ONLY, STRING, Value, WRITE_ONLY,
};

pub type CameraSlot = Rc<RefCell<Option<Camera>>>;

pub struct ControlRow {
    pub widget: gtk::Box,
    control: Control,
    label: String,
    editor: Editor,
    detail: gtk::Label,
    apply: gtk::Button,
    baseline: RefCell<Option<Value>>,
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
        let widget = gtk::Box::new(Orientation::Horizontal, 16);
        widget.add_css_class("control-row");

        let label = friendly_name(control);
        let labels = gtk::Box::new(Orientation::Vertical, 3);
        labels.set_hexpand(true);
        labels.set_valign(Align::Center);
        let title = gtk::Label::builder()
            .label(&label)
            .xalign(0.0)
            .wrap(true)
            .build();
        title.add_css_class("control-title");
        let detail = gtk::Label::builder().xalign(0.0).wrap(true).build();
        detail.add_css_class("control-detail");
        labels.append(&title);
        labels.append(&detail);
        widget.append(&labels);

        let editor = Editor::new(camera, control);
        if let Some(input) = editor.widget() {
            input.set_valign(Align::Center);
            input.set_tooltip_text(Some(&label));
            crate::set_accessible_label(&input, &label);
            widget.append(&input);
        }

        let apply = gtk::Button::with_label(if control.kind == BUTTON {
            "Run"
        } else {
            "Apply"
        });
        if control.kind != BUTTON {
            apply.add_css_class("suggested-action");
        }
        apply.set_valign(Align::Center);
        crate::set_accessible_label(
            &apply,
            &format!("{} {label}", apply.label().unwrap_or_default()),
        );
        widget.append(&apply);
        widget.set_tooltip_text(Some(&metadata(control)));

        let row = Self {
            widget,
            control,
            label,
            editor,
            detail,
            apply,
            baseline: RefCell::new(None),
        };
        row.sync(camera, true);
        row
    }

    pub fn connect(rows: &Rc<Vec<Self>>, camera: &CameraSlot, status: &gtk::Label) {
        for (index, row) in rows.iter().enumerate() {
            let rows = Rc::downgrade(rows);
            let camera = Rc::clone(camera);
            let status = status.clone();
            row.apply.connect_clicked(move |_| {
                let Some(rows) = rows.upgrade() else { return };
                let row = &rows[index];
                let camera = camera.borrow();
                let Some(camera) = camera.as_ref() else {
                    return;
                };
                match row.editor.value().and_then(|value| {
                    camera
                        .set(row.control, value.clone())
                        .map_err(|error| error.to_string())?;
                    Ok(value)
                }) {
                    Ok(requested) => {
                        let mut current = None;
                        for (updated, other) in rows.iter().enumerate() {
                            let value = other.sync(camera, updated == index);
                            if updated == index {
                                current = value;
                            }
                        }
                        let message = match current {
                            Some(value) if value == requested => format!("{} applied", row.label),
                            Some(value) => format!(
                                "{} · Camera reports {}",
                                row.label,
                                row.editor.display(&value)
                            ),
                            None => format!("{} · Write accepted", row.label),
                        };
                        status.set_text(&message);
                        status.remove_css_class("error-status");
                    }
                    Err(error) => {
                        row.sync(camera, false);
                        status.set_text(&format!("{} · {error}", row.label));
                        status.add_css_class("error-status");
                    }
                }
            });
        }
    }

    fn sync(&self, camera: &Camera, force: bool) -> Option<Value> {
        let control = match camera.control(self.control.id) {
            Ok(control) => control,
            Err(error) => {
                self.apply.set_sensitive(false);
                if let Some(input) = self.editor.widget() {
                    input.set_sensitive(false);
                }
                self.detail
                    .set_text(&format!("Control unavailable · {error}"));
                return None;
            }
        };
        let writable = control.writable() && !matches!(self.editor, Editor::Unavailable(_));
        self.apply.set_visible(
            control.flags & READ_ONLY == 0 && !matches!(self.editor, Editor::Unavailable(_)),
        );
        self.apply.set_sensitive(writable);
        if let Some(input) = self.editor.widget() {
            input.set_sensitive(writable);
        }

        let current = control.readable().then(|| camera.get(control));
        if let Some(Ok(value)) = &current {
            let edited = self.editor.value().ok().as_ref() != self.baseline.borrow().as_ref();
            if force || !edited || self.baseline.borrow().is_none() {
                self.editor.show(value);
                self.baseline.replace(self.editor.value().ok());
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
        self.detail.set_visible(!parts.is_empty());
        self.detail.set_text(&parts.join(" · "));
        current.and_then(Result::ok)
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
                scale.set_width_request(150);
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
