use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::fs;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::ptr::{self, NonNull};

pub const INTEGER: u32 = 1;
pub const BOOLEAN: u32 = 2;
pub const MENU: u32 = 3;
pub const BUTTON: u32 = 4;
pub const INTEGER64: u32 = 5;
const CLASS: u32 = 6;
pub const STRING: u32 = 7;
pub const BITMASK: u32 = 8;
pub const INTEGER_MENU: u32 = 9;

pub const DISABLED: u32 = 0x0001;
pub const GRABBED: u32 = 0x0002;
pub const READ_ONLY: u32 = 0x0004;
pub const INACTIVE: u32 = 0x0010;
pub const WRITE_ONLY: u32 = 0x0040;
const HAS_PAYLOAD: u32 = 0x0100;
const DYNAMIC_ARRAY: u32 = 0x0800;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Control {
    pub id: u32,
    pub kind: u32,
    pub flags: u32,
    elem_size: u32,
    elems: u32,
    nr_of_dims: u32,
    dims: [u32; 4],
    pub min: i64,
    pub max: i64,
    pub default_value: i64,
    pub step: u64,
    name: [c_char; 32],
}

unsafe extern "C" {
    fn camera_open(path: *const c_char, camera: *mut *mut c_void) -> c_int;
    fn camera_close(camera: *mut c_void);
    fn camera_name(camera: *mut c_void, name: *mut c_char, len: usize) -> c_int;
    fn camera_next_control(camera: *mut c_void, after: u32, result: *mut Control) -> c_int;
    fn camera_control(camera: *mut c_void, id: u32, result: *mut Control) -> c_int;
    fn camera_menu_entry(
        camera: *mut c_void,
        id: u32,
        index: u32,
        integer: *mut i64,
        label: *mut c_char,
        len: usize,
    ) -> c_int;
    fn camera_get_scalar(camera: *mut c_void, id: u32, kind: u32, value: *mut i64) -> c_int;
    fn camera_set_scalar(camera: *mut c_void, id: u32, kind: u32, value: i64) -> c_int;
    fn camera_get_payload(camera: *mut c_void, id: u32, data: *mut c_void, size: u32) -> c_int;
    fn camera_set_payload(camera: *mut c_void, id: u32, data: *const c_void, size: u32) -> c_int;
}

pub struct Camera(NonNull<c_void>);

#[derive(Clone, PartialEq, Eq)]
pub enum Value {
    Number(i64),
    Text(String),
    Bytes(Vec<u8>),
}

impl Control {
    pub fn name(self) -> String {
        c_text(&self.name)
    }

    pub fn is_payload(self) -> bool {
        self.flags & HAS_PAYLOAD != 0 || self.kind == STRING
    }

    pub fn readable(self) -> bool {
        self.flags & (WRITE_ONLY | DISABLED) == 0 && self.kind != BUTTON
    }

    pub fn writable(self) -> bool {
        self.flags & (DISABLED | GRABBED | INACTIVE | READ_ONLY) == 0
    }

    fn payload_size(self) -> io::Result<u32> {
        self.elem_size
            .checked_mul(self.elems)
            .filter(|size| *size > 0 && *size <= c_int::MAX as u32)
            .ok_or_else(|| io::Error::other("The driver reported an invalid payload size"))
    }

    pub fn payload_hint(self) -> String {
        match self.payload_size() {
            Ok(size) if self.flags & DYNAMIC_ARRAY != 0 => {
                format!(
                    "Up to {size} bytes · {} bytes per element · hexadecimal",
                    self.elem_size
                )
            }
            Ok(size) => format!("{size} bytes · hexadecimal"),
            Err(error) => error.to_string(),
        }
    }
}

impl Camera {
    pub fn open(path: &Path) -> io::Result<Self> {
        let path = CString::new(path.as_os_str().as_bytes())?;
        let mut camera = ptr::null_mut();
        check(unsafe { camera_open(path.as_ptr(), &mut camera) })?;
        NonNull::new(camera)
            .map(Self)
            .ok_or_else(|| io::Error::other("Camera did not open"))
    }

    pub fn name(&self) -> io::Result<String> {
        let mut name = [0; 64];
        check(unsafe { camera_name(self.0.as_ptr(), name.as_mut_ptr(), name.len()) })?;
        Ok(c_text(&name))
    }

    pub fn controls(&self) -> io::Result<Vec<Control>> {
        let mut controls = Vec::new();
        let mut id = 0;
        loop {
            let mut control = Control::default();
            if check(unsafe { camera_next_control(self.0.as_ptr(), id, &mut control) })? == 0 {
                return Ok(controls);
            }
            if control.id <= id {
                return Err(io::Error::other(
                    "The driver returned a repeated control ID",
                ));
            }
            if control.kind != CLASS {
                controls.push(control);
            }
            id = control.id;
        }
    }

    pub fn control(&self, id: u32) -> io::Result<Control> {
        let mut control = Control::default();
        check(unsafe { camera_control(self.0.as_ptr(), id, &mut control) })?;
        Ok(control)
    }

    pub fn menu(&self, control: Control) -> io::Result<Vec<(i64, String)>> {
        let mut items = Vec::new();
        for index in control.min..=control.max {
            let index = u32::try_from(index).map_err(io::Error::other)?;
            let mut name = [0; 32];
            let mut integer = 0;
            let result = if control.kind == INTEGER_MENU {
                unsafe {
                    camera_menu_entry(
                        self.0.as_ptr(),
                        control.id,
                        index,
                        &mut integer,
                        ptr::null_mut(),
                        0,
                    )
                }
            } else {
                unsafe {
                    camera_menu_entry(
                        self.0.as_ptr(),
                        control.id,
                        index,
                        ptr::null_mut(),
                        name.as_mut_ptr(),
                        name.len(),
                    )
                }
            };
            if result == -libc::EINVAL {
                continue;
            }
            check(result)?;
            let label = if control.kind == INTEGER_MENU {
                integer.to_string()
            } else {
                c_text(&name)
            };
            items.push((i64::from(index), label));
        }
        Ok(items)
    }

    pub fn get(&self, control: Control) -> io::Result<Value> {
        if control.is_payload() {
            let size = control.payload_size()?;
            let mut bytes = Vec::new();
            bytes
                .try_reserve_exact(size as usize)
                .map_err(io::Error::other)?;
            bytes.resize(size as usize, 0u8);
            let count = check(unsafe {
                camera_get_payload(self.0.as_ptr(), control.id, bytes.as_mut_ptr().cast(), size)
            })?;
            if count as u32 > size {
                return Err(io::Error::other(
                    "The driver returned an invalid payload size",
                ));
            }
            bytes.truncate(count as usize);
            if control.kind == STRING {
                return Ok(Value::Text(
                    String::from_utf8_lossy(
                        bytes.split(|byte| *byte == 0).next().unwrap_or_default(),
                    )
                    .into_owned(),
                ));
            }
            return Ok(Value::Bytes(bytes));
        }
        let mut value = 0;
        check(unsafe { camera_get_scalar(self.0.as_ptr(), control.id, control.kind, &mut value) })?;
        Ok(Value::Number(value))
    }

    pub fn set(&self, control: Control, value: Value) -> io::Result<()> {
        let control = self.control(control.id)?;
        if !control.writable() {
            return Err(io::Error::other(
                "This control is currently locked by the camera",
            ));
        }
        let result = match value {
            Value::Number(value) => {
                if matches!(control.kind, INTEGER | INTEGER64)
                    && (value < control.min
                        || value > control.max
                        || (i128::from(value) - i128::from(control.min))
                            % i128::from(control.step.max(1))
                            != 0)
                {
                    return Err(io::Error::other(format!(
                        "Use a value from {} to {} in steps of {}",
                        control.min,
                        control.max,
                        control.step.max(1)
                    )));
                }
                if control.kind == BITMASK && (value < 0 || value & !control.max != 0) {
                    return Err(io::Error::other(format!(
                        "Use bits within mask {:#x}",
                        control.max
                    )));
                }
                unsafe { camera_set_scalar(self.0.as_ptr(), control.id, control.kind, value) }
            }
            Value::Text(value) => {
                let len = i64::try_from(value.len()).map_err(io::Error::other)?;
                if len < control.min
                    || len > control.max
                    || (len - control.min) as u64 % control.step.max(1) != 0
                {
                    return Err(io::Error::other(format!(
                        "Use {} to {} bytes in steps of {}",
                        control.min,
                        control.max,
                        control.step.max(1)
                    )));
                }
                let bytes = CString::new(value)?.into_bytes_with_nul();
                self.set_payload(control, &bytes)?;
                return Ok(());
            }
            Value::Bytes(bytes) => {
                self.set_payload(control, &bytes)?;
                return Ok(());
            }
        };
        check(result).map(|_| ())
    }

    fn set_payload(&self, control: Control, bytes: &[u8]) -> io::Result<()> {
        let capacity = control.payload_size()?;
        let size = u32::try_from(bytes.len()).map_err(io::Error::other)?;
        let valid = if control.kind == STRING {
            size <= capacity
        } else if control.flags & DYNAMIC_ARRAY != 0 {
            size > 0 && size <= capacity && size % control.elem_size == 0
        } else {
            size == capacity
        };
        if !valid {
            return Err(io::Error::other(control.payload_hint()));
        }
        check(unsafe {
            camera_set_payload(self.0.as_ptr(), control.id, bytes.as_ptr().cast(), size)
        })
        .map(|_| ())
    }
}

impl Drop for Camera {
    fn drop(&mut self) {
        unsafe { camera_close(self.0.as_ptr()) };
    }
}

#[derive(Clone)]
pub struct Device {
    pub path: PathBuf,
    pub name: String,
}

pub fn devices() -> io::Result<Vec<Device>> {
    let mut devices = Vec::new();
    for entry in fs::read_dir("/sys/class/video4linux")? {
        let entry = entry?;
        let file = entry.file_name();
        let file = file.to_string_lossy();
        let Some(index) = file
            .strip_prefix("video")
            .and_then(|index| index.parse::<u32>().ok())
        else {
            continue;
        };
        let path = Path::new("/dev").join(file.as_ref());
        let name = match Camera::open(&path) {
            Ok(camera) => camera.name()?,
            Err(error)
                if matches!(
                    error.raw_os_error(),
                    Some(libc::ENODEV | libc::ENOTTY | libc::ENOENT)
                ) =>
            {
                continue;
            }
            Err(_) => fs::read_to_string(entry.path().join("name"))
                .unwrap_or_else(|_| file.to_string())
                .trim()
                .to_owned(),
        };
        devices.push((
            !name.to_ascii_lowercase().contains("obsbot meet se"),
            index,
            Device { path, name },
        ));
    }
    devices.sort_by_key(|(other, index, _)| (*other, *index));
    Ok(devices.into_iter().map(|(_, _, device)| device).collect())
}

fn check(result: c_int) -> io::Result<c_int> {
    if result < 0 {
        Err(io::Error::from_raw_os_error(-result))
    } else {
        Ok(result)
    }
}

fn c_text(data: &[c_char]) -> String {
    let bytes: Vec<u8> = data.iter().map(|byte| *byte as u8).collect();
    CStr::from_bytes_until_nul(&bytes).map_or_else(
        |_| String::from_utf8_lossy(&bytes).into_owned(),
        |value| value.to_string_lossy().into_owned(),
    )
}
