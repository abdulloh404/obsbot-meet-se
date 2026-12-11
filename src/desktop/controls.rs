use std::collections::HashMap;
use std::fmt::Write;
use std::io;
use std::path::Path;
use std::sync::LazyLock;
use std::time::Duration;

use serde_json::{Value as Json, json};

use crate::camera::{
    self, BITMASK, BOOLEAN, BUTTON, Camera, Control, DISABLED, Device, GRABBED, INACTIVE, INTEGER,
    INTEGER_MENU, INTEGER64, MENU, READ_ONLY, STRING, Value, WRITE_ONLY,
};
use crate::obsbot::{self, ObsbotError, VendorCamera, VendorControl, VendorControlId};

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
const SECTIONS: [(&str, &str); 8] = [
    ("image", "Picture"),
    ("image", "Exposure & lighting"),
    ("image", "White balance"),
    ("lens", "Focus"),
    ("lens", "Zoom"),
    ("lens", "Pan & tilt"),
    ("lens", "Lens settings"),
    ("other", "Other controls"),
];

static DEFAULTS: LazyLock<HashMap<u32, i64>> = LazyLock::new(|| {
    include_str!("../../default.ini")
        .lines()
        .filter_map(|line| {
            let mut fields = line.trim_start().trim_start_matches(';').split_whitespace();
            let _name = fields.next()?;
            let id = u32::from_str_radix(fields.next()?.strip_prefix("0x")?, 16).ok()?;
            let raw_value = fields.find_map(|field| field.strip_prefix("default="))?;
            let value = match raw_value.strip_prefix("0x") {
                Some(hex) => i64::from_str_radix(hex, 16),
                None => raw_value.parse(),
            };
            Some((id, value.ok()?))
        })
        .collect()
});

pub(super) fn list() -> Result<Json, String> {
    let cameras: Vec<_> = devices()?
        .into_iter()
        .map(|device| {
            let name = device.name.trim();
            let name = name
                .split_once(':')
                .filter(|(model, alias)| model.trim() == alias.trim())
                .map_or(name, |(model, _)| model.trim());
            json!({"path": device.path, "name": name})
        })
        .collect();
    Ok(json!(cameras))
}

pub(super) fn validate_device(path: &str) -> Result<(), String> {
    let video_node = path.strip_prefix("/dev/video").and_then(|suffix| {
        let number = suffix.parse::<u32>().ok()?;
        (suffix == number.to_string()).then_some(number)
    });
    if video_node.is_some()
        && devices()?
            .iter()
            .any(|device| device.path.as_path() == Path::new(path))
    {
        Ok(())
    } else {
        Err("Select an available camera".into())
    }
}

pub(super) fn read(path: &str) -> Result<Json, String> {
    validate_device(path)?;
    let path = Path::new(path);
    let camera = open(path)?;
    snapshot(&camera, VendorCamera::open(path), None)
}

pub(super) fn write(path: &str, id: &str, value: &str) -> Result<Json, String> {
    validate_device(path)?;
    let path = Path::new(path);
    let camera = open(path)?;

    if let Some(id) = id.strip_prefix("vendor:") {
        let id = id.parse::<u32>().map_err(|_| "Unknown OBSBOT setting")?;
        let control = obsbot::CONTROLS
            .iter()
            .find(|control| control.id as u32 == id)
            .ok_or("Unknown OBSBOT setting")?;
        let value = value
            .trim()
            .parse::<i32>()
            .map_err(|_| "Enter a whole number")?;
        let vendor = VendorCamera::open(path).map_err(|error| error.to_string())?;
        let previous = vendor.get(control.id).map_err(|error| error.to_string())?;
        if !vendor_accepts(control, previous) {
            return Err("The current value cannot be restored".into());
        }
        if previous != value {
            vendor
                .set(control.id, value)
                .map_err(|error| error.to_string())?;
        }
        let mut state = snapshot(&camera, Ok(vendor), Some((control.id, value)))?;
        state["previousValue"] = json!(previous.to_string());
        return Ok(state);
    }

    let id = id.parse::<u32>().map_err(|_| "Unknown camera control")?;
    let control = camera.control(id).map_err(|error| error.to_string())?;
    let options = menu_options(&camera, control)?;
    let value = parse_value(control, value)?;
    if !supports(control, &options, &value) {
        return Err(limits(control));
    }

    let command = is_command(control);
    let previous = if command {
        None
    } else {
        if !control.readable() {
            return Err("The current value cannot be restored".into());
        }
        let previous = camera.get(control).map_err(|error| error.to_string())?;
        if !supports(control, &options, &previous) {
            return Err("The current value cannot be restored".into());
        }
        Some(previous)
    };
    if previous.as_ref() != Some(&value) {
        camera
            .set(control, value)
            .map_err(|error| error.to_string())?;
    }
    let mut state = snapshot(&camera, VendorCamera::open(path), None)?;
    state["previousValue"] = json!(previous.as_ref().map(display_value));
    Ok(state)
}

fn devices() -> Result<Vec<Device>, String> {
    match camera::devices() {
        Ok(devices) => Ok(devices),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(format!("Could not find cameras · {error}")),
    }
}

fn open(path: &Path) -> Result<Camera, String> {
    Camera::open(path).map_err(|error| format!("Could not open {} · {error}", path.display()))
}

fn snapshot(
    camera: &Camera,
    vendor: Result<VendorCamera, ObsbotError>,
    expected: Option<(VendorControlId, i32)>,
) -> Result<Json, String> {
    let mut controls = camera
        .controls()
        .map_err(|error| format!("Could not read camera controls · {error}"))?;
    controls.sort_by_key(|control| section_index(control.id));
    let mut settings: Vec<_> = controls
        .into_iter()
        .map(|control| camera_control(camera, control))
        .collect();

    let (vendor_error, vendor_info) = match vendor {
        Ok(vendor) => {
            settings.extend(
                obsbot::CONTROLS
                    .iter()
                    .map(|control| vendor_control(&vendor, control, expected)),
            );
            let info = vendor.info().ok().map(|info| {
                json!({"model": info.model, "serial": info.serial, "firmware": info.firmware})
            });
            (None, info)
        }
        Err(error) => (Some(error.to_string()), None),
    };
    Ok(json!({"controls": settings, "vendorError": vendor_error, "vendorInfo": vendor_info}))
}

fn camera_control(camera: &Camera, control: Control) -> Json {
    let options = menu_options(camera, control);
    let choices = options.as_deref().unwrap_or_default();
    let current = control.readable().then(|| camera.get(control));
    let value = current.as_ref().and_then(|result| result.as_ref().ok());
    let command = is_command(control);
    let restorable = value.is_some_and(|value| supports(control, choices, value));
    let writable = control.writable() && options.is_ok() && (command || restorable);
    let bundled_default = DEFAULTS.get(&control.id).copied().filter(|_| !command);
    let reset_error = bundled_default.and_then(|value| {
        if control.flags & (READ_ONLY | DISABLED) != 0 {
            return control_state(control).map(str::to_owned);
        }
        if !supports(control, choices, &Value::Number(value)) {
            return Some(format!("Default {value} is unavailable on this camera"));
        }
        None
    });
    let reset = bundled_default.filter(|_| reset_error.is_none());
    let (tab, section) = SECTIONS[section_index(control.id)];

    let mut details = vec![limits(control)];
    if let Some(state) = control_state(control) {
        details.push(state.into());
    }
    if let Some(Err(error)) = current.as_ref().filter(|_| control.flags & INACTIVE == 0) {
        details.push(format!("Could not read the current value · {error}"));
    }
    if let Err(error) = &options {
        details.push(error.clone());
    }
    if control.writable() && !command && !restorable && value.is_some() {
        details.push("The current value cannot be restored".into());
    }

    let options: Vec<_> = choices
        .iter()
        .map(|(value, label)| json!({"value": value.to_string(), "label": label}))
        .collect();
    json!({
        "id": control.id.to_string(),
        "name": friendly_name(control),
        "tab": tab,
        "section": section,
        "kind": editor_kind(control),
        "value": value.map(display_value),
        "options": options,
        "min": control.min.to_string(),
        "max": control.max.to_string(),
        "step": control.step.max(1).to_string(),
        "writable": writable,
        "readable": control.readable(),
        "inactive": control.flags & INACTIVE != 0,
        "command": command,
        "details": details.join(" · "),
        "reset": reset.map(|value| value.to_string()),
        "resetError": reset_error,
    })
}

fn vendor_control(
    camera: &VendorCamera,
    control: &VendorControl,
    expected: Option<(VendorControlId, i32)>,
) -> Json {
    let current = vendor_readback(camera, control.id, expected);
    let value = current.as_ref().copied().ok();
    let writable = value.is_some_and(|value| vendor_accepts(control, value));
    let details = match &current {
        Ok(value) if !writable => format!(
            "{} · Current value {value} cannot be restored",
            control.description
        ),
        Err(error) => format!("{} · {error}", control.description),
        _ => control.description.to_owned(),
    };
    let options: Vec<_> = control
        .options
        .iter()
        .enumerate()
        .map(|(value, label)| json!({"value": value.to_string(), "label": label}))
        .collect();
    let (min, max) = control
        .range
        .unwrap_or((0, control.options.len().saturating_sub(1) as i32));
    json!({
        "id": format!("vendor:{}", control.id as u32),
        "name": control.name,
        "tab": "obsbot",
        "section": vendor_section(control.id),
        "kind": if control.range.is_some() { "number" } else { "select" },
        "value": value.map(|value| value.to_string()),
        "options": options,
        "min": min.to_string(),
        "max": max.to_string(),
        "step": "1",
        "writable": writable,
        "readable": value.is_some(),
        "inactive": false,
        "command": false,
        "details": details,
        "reset": Json::Null,
        "resetError": Json::Null,
    })
}

fn vendor_readback(
    camera: &VendorCamera,
    id: VendorControlId,
    expected: Option<(VendorControlId, i32)>,
) -> Result<i32, ObsbotError> {
    let mut current = camera.get(id);
    if let Some((_, value)) = expected.filter(|(written, _)| *written as u32 == id as u32) {
        for _ in 0..2 {
            if current.as_ref().is_ok_and(|&actual| actual == value) {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
            current = camera.get(id);
        }
    }
    current
}

fn menu_options(camera: &Camera, control: Control) -> Result<Vec<(i64, String)>, String> {
    if !matches!(control.kind, MENU | INTEGER_MENU) || control.is_payload() {
        return Ok(Vec::new());
    }
    let options = camera
        .menu(control)
        .map_err(|error| format!("Could not read options · {error}"))?;
    if options.is_empty() {
        Err("No options reported by the camera".into())
    } else {
        Ok(options)
    }
}

fn is_command(control: Control) -> bool {
    control.kind == BUTTON
        || control.flags & (WRITE_ONLY | EXECUTE_ON_WRITE) != 0
        || MOTION_COMMANDS.contains(&control.id)
}

fn editor_kind(control: Control) -> &'static str {
    if control.kind == STRING {
        return "text";
    }
    if control.is_payload() {
        return "bytes";
    }
    match control.kind {
        BUTTON => "action",
        BOOLEAN => "toggle",
        MENU | INTEGER_MENU => "select",
        INTEGER
            if control.min < control.max
                && control.min >= 0
                && control.max <= 255
                && control.step == 1 =>
        {
            "range"
        }
        _ => "number",
    }
}

fn supports(control: Control, options: &[(i64, String)], value: &Value) -> bool {
    match (value, control.kind) {
        (Value::Text(value), STRING) => {
            let size = value.len() as i128;
            (i128::from(control.min)..=i128::from(control.max)).contains(&size)
                && (size - i128::from(control.min)) % i128::from(control.step.max(1)) == 0
        }
        (Value::Bytes(_), _) => control.is_payload() && control.kind != STRING,
        (Value::Number(_), _) if control.is_payload() => false,
        (Value::Number(value), BOOLEAN) => (0..=1).contains(value),
        (Value::Number(value), BUTTON) => *value == 0,
        (Value::Number(value), MENU | INTEGER_MENU) => {
            options.iter().any(|(choice, _)| choice == value)
        }
        (Value::Number(value), BITMASK) => *value >= 0 && value & !control.max == 0,
        (Value::Number(value), INTEGER | INTEGER64) => {
            (control.min..=control.max).contains(value)
                && (i128::from(*value) - i128::from(control.min)) % i128::from(control.step.max(1))
                    == 0
        }
        (Value::Number(value), _) => i32::try_from(*value).is_ok(),
        _ => false,
    }
}

fn parse_value(control: Control, value: &str) -> Result<Value, String> {
    if control.kind == STRING {
        return Ok(Value::Text(value.to_owned()));
    }
    if control.is_payload() {
        let digits: Vec<_> = value
            .bytes()
            .filter(|byte| !byte.is_ascii_whitespace())
            .collect();
        return digits
            .chunks(2)
            .map(|pair| {
                std::str::from_utf8(pair)
                    .ok()
                    .filter(|text| {
                        text.len() == 2 && text.bytes().all(|byte| byte.is_ascii_hexdigit())
                    })
                    .and_then(|text| u8::from_str_radix(text, 16).ok())
                    .ok_or_else(|| "Enter pairs of hexadecimal digits".to_owned())
            })
            .collect::<Result<Vec<_>, _>>()
            .map(Value::Bytes);
    }
    let value = value.trim();
    let hex = value
        .strip_prefix("0x")
        .or_else(|| value.strip_prefix("0X"));
    let number = match hex {
        Some(hex) if control.kind == BITMASK => i64::from_str_radix(hex, 16),
        _ => value.parse(),
    };
    number.map(Value::Number).map_err(|_| {
        if control.kind == BITMASK {
            "Enter a decimal or hexadecimal mask"
        } else {
            "Enter a whole number"
        }
        .into()
    })
}

fn display_value(value: &Value) -> String {
    match value {
        Value::Number(value) => value.to_string(),
        Value::Text(value) => value.clone(),
        Value::Bytes(bytes) => {
            let mut text = String::with_capacity(bytes.len().saturating_mul(3));
            for (index, byte) in bytes.iter().enumerate() {
                if index > 0 {
                    text.push(' ');
                }
                let _ = write!(text, "{byte:02x}");
            }
            text
        }
    }
}

fn limits(control: Control) -> String {
    match control.kind {
        STRING => format!(
            "Use {} to {} bytes in steps of {}",
            control.min,
            control.max,
            control.step.max(1)
        ),
        _ if control.is_payload() => control.payload_hint(),
        BOOLEAN => "Use 0 or 1".into(),
        MENU | INTEGER_MENU => "Choose a value listed by the camera".into(),
        BITMASK => format!("Use bits within mask {:#x}", control.max),
        BUTTON => "Runs immediately".into(),
        _ => format!(
            "Use a value from {} to {} in steps of {}",
            control.min,
            control.max,
            control.step.max(1)
        ),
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

fn friendly_name(control: Control) -> String {
    let name = control.name();
    match name.as_str() {
        "Exposure, Auto" => "Exposure mode".into(),
        "Exposure Time, Absolute" => "Exposure time".into(),
        "White Balance, Automatic" => "Automatic white balance".into(),
        "Focus, Auto" | "Focus, Automatic Continuous" => "Continuous autofocus".into(),
        _ => name,
    }
}

fn section_index(id: u32) -> usize {
    match id {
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

fn vendor_accepts(control: &VendorControl, value: i32) -> bool {
    match control.range {
        Some((min, max)) => (min..=max).contains(&value),
        None => value >= 0 && (value as usize) < control.options.len(),
    }
}

fn vendor_section(id: VendorControlId) -> &'static str {
    use VendorControlId::*;
    match id {
        AutoFraming | FieldOfView => "Framing",
        Hdr | FaceExposure | FaceFocus | Mirror => "Image",
        GestureFraming | GestureFramingStyle | GestureZoom | GestureZoomRatio => "Gestures",
        NoiseReduction | MicrophoneAutoGain | MicrophoneDistance | MicrophoneInSleep => {
            "Microphone"
        }
        Sleep | AutoSleep | StatusLight => "Power & status light",
    }
}
