//! ควบคุม UVC Extension Unit ของ OBSBOT Meet SE ผ่าน video device ที่เลือก

use std::ffi::c_int;
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{FileTypeExt, MetadataExt, OpenOptionsExt};
use std::path::Path;

unsafe extern "C" {
    fn obsbot_probe(fd: c_int) -> c_int;
    fn obsbot_read(fd: c_int, id: u32, value: *mut i32) -> c_int;
    fn obsbot_write(fd: c_int, id: u32, value: i32) -> c_int;
}

#[derive(Clone, Copy)]
#[repr(u32)]
pub enum VendorControlId {
    AutoFraming = 1,
    FaceExposure,
    FaceFocus,
    Hdr,
    Mirror,
    Sleep,
    AutoSleep,
    MicrophoneInSleep,
    MicrophoneAutoGain,
    MicrophoneDistance,
    NoiseReduction,
    StatusLight,
    GestureFraming,
    GestureFramingStyle,
    GestureZoom,
    GestureZoomRatio,
    FieldOfView,
}

pub struct VendorControl {
    pub id: VendorControlId,
    pub name: &'static str,
    pub description: &'static str,
    pub options: &'static [&'static str],
    pub range: Option<(i32, i32)>,
}

const OFF_ON: &[&str] = &["Off", "On"];

pub const CONTROLS: &[VendorControl] = &[
    VendorControl {
        id: VendorControlId::AutoFraming,
        name: "AI auto framing",
        description: "Keep a group or one person in the frame automatically",
        options: &["Off", "Group", "Upper body", "Close-up"],
        range: None,
    },
    VendorControl {
        id: VendorControlId::Hdr,
        name: "HDR",
        description: "Balance bright and dark areas in supported camera modes",
        options: OFF_ON,
        range: None,
    },
    VendorControl {
        id: VendorControlId::FieldOfView,
        name: "Field of view",
        description: "Choose how much of the scene is visible",
        options: &["Wide", "Medium", "Narrow"],
        range: None,
    },
    VendorControl {
        id: VendorControlId::FaceExposure,
        name: "Face auto exposure",
        description: "Meter exposure using faces",
        options: OFF_ON,
        range: None,
    },
    VendorControl {
        id: VendorControlId::FaceFocus,
        name: "Face autofocus",
        description: "Prioritize faces when focusing automatically",
        options: OFF_ON,
        range: None,
    },
    VendorControl {
        id: VendorControlId::Mirror,
        name: "Mirror image",
        description: "Flip the camera image horizontally",
        options: OFF_ON,
        range: None,
    },
    VendorControl {
        id: VendorControlId::GestureFraming,
        name: "Framing gesture",
        description: "Toggle auto framing with a hand gesture",
        options: OFF_ON,
        range: None,
    },
    VendorControl {
        id: VendorControlId::GestureFramingStyle,
        name: "Gesture framing style",
        description: "Choose the crop when you turn on framing with a gesture",
        options: &["Automatic", "Close-up", "Half body", "Full body"],
        range: None,
    },
    VendorControl {
        id: VendorControlId::GestureZoom,
        name: "Zoom gesture",
        description: "Toggle zoom with a hand gesture",
        options: OFF_ON,
        range: None,
    },
    VendorControl {
        id: VendorControlId::GestureZoomRatio,
        name: "Gesture zoom level",
        description: "100–400% · 100% is 1× zoom",
        options: &[],
        range: Some((100, 400)),
    },
    VendorControl {
        id: VendorControlId::NoiseReduction,
        name: "Microphone noise reduction",
        description: "Reduce background noise from the built-in microphone",
        options: OFF_ON,
        range: None,
    },
    VendorControl {
        id: VendorControlId::MicrophoneAutoGain,
        name: "Microphone auto gain",
        description: "Adjust the microphone level automatically",
        options: OFF_ON,
        range: None,
    },
    VendorControl {
        id: VendorControlId::MicrophoneDistance,
        name: "Microphone pickup distance",
        description: "Select the approximate distance to the speaker",
        options: &["Near", "Standard", "Far"],
        range: None,
    },
    VendorControl {
        id: VendorControlId::Sleep,
        name: "Camera power state",
        description: "Pause the camera or wake it",
        options: &["Awake", "Asleep"],
        range: None,
    },
    VendorControl {
        id: VendorControlId::AutoSleep,
        name: "Auto-sleep delay",
        description: "Seconds before sleep · 0 disables auto sleep",
        options: &[],
        range: Some((0, 65_535)),
    },
    VendorControl {
        id: VendorControlId::MicrophoneInSleep,
        name: "Microphone in sleep mode",
        description: "Keep the microphone available while the camera sleeps",
        options: OFF_ON,
        range: None,
    },
    VendorControl {
        id: VendorControlId::StatusLight,
        name: "Status light brightness",
        description: "Adjust the camera's indicator light",
        options: &["Off", "Low", "Medium", "High"],
        range: None,
    },
];

#[derive(Clone)]
pub struct VendorInfo {
    pub model: String,
    pub serial: String,
    pub firmware: String,
}

#[derive(Debug)]
pub enum ObsbotError {
    NotMeetSe,
    ExtensionUnavailable,
    Operation(io::Error),
}

impl fmt::Display for ObsbotError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotMeetSe => {
                formatter.write_str("Select an OBSBOT Meet SE to use these settings.")
            }
            Self::ExtensionUnavailable => {
                formatter.write_str("The camera did not expose the expected OBSBOT UVC extension.")
            }
            Self::Operation(error) => error.fmt(formatter),
        }
    }
}

impl std::error::Error for ObsbotError {}

impl From<io::Error> for ObsbotError {
    fn from(error: io::Error) -> Self {
        Self::Operation(error)
    }
}

pub struct VendorCamera {
    device: File,
    info: VendorInfo,
}

impl VendorCamera {
    pub fn open(path: &Path) -> Result<Self, ObsbotError> {
        let device = OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(path)?;
        let metadata = device.metadata()?;
        if !metadata.file_type().is_char_device() {
            return Err(ObsbotError::NotMeetSe);
        }

        // ใช้หมายเลขของ file descriptor ที่เปิดแล้วเพื่อให้ตรงกับ USB device ที่จะส่งคำสั่ง
        let major = libc::major(metadata.rdev());
        let minor = libc::minor(metadata.rdev());
        let interface = fs::canonicalize(format!("/sys/dev/char/{major}:{minor}/device"))
            .map_err(|_| ObsbotError::NotMeetSe)?;
        let (usb, vendor) = interface
            .ancestors()
            .find_map(|path| {
                fs::read_to_string(path.join("idVendor"))
                    .ok()
                    .map(|vendor| (path, vendor))
            })
            .ok_or(ObsbotError::NotMeetSe)?;
        let product = fs::read_to_string(usb.join("idProduct"))?;
        if vendor.trim() != "3564" || product.trim() != "fefe" {
            return Err(ObsbotError::NotMeetSe);
        }

        let result = unsafe { obsbot_probe(device.as_raw_fd()) };
        if matches!(
            -result,
            libc::ENOTTY | libc::EINVAL | libc::ENOENT | libc::EOPNOTSUPP
        ) {
            return Err(ObsbotError::ExtensionUnavailable);
        }
        check(result)?;

        let model =
            fs::read_to_string(usb.join("product")).unwrap_or_else(|_| "OBSBOT Meet SE".into());
        let serial = fs::read_to_string(usb.join("serial")).unwrap_or_default();
        let info = VendorInfo {
            model: model.trim().into(),
            serial: serial.trim().into(),
            firmware: String::new(),
        };
        Ok(Self { device, info })
    }

    pub fn info(&self) -> Result<VendorInfo, ObsbotError> {
        Ok(self.info.clone())
    }

    pub fn get(&self, id: VendorControlId) -> Result<i32, ObsbotError> {
        let mut value = 0;
        check(unsafe { obsbot_read(self.device.as_raw_fd(), id as u32, &mut value) })?;
        Ok(value)
    }

    pub fn set(&self, id: VendorControlId, value: i32) -> Result<(), ObsbotError> {
        let control = CONTROLS
            .iter()
            .find(|control| control.id as u32 == id as u32)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "Unknown camera setting"))?;
        let valid = match control.range {
            Some((min, max)) => (min..=max).contains(&value),
            None => value >= 0 && (value as usize) < control.options.len(),
        };
        if !valid {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Value outside the camera setting range",
            )
            .into());
        }
        check(unsafe { obsbot_write(self.device.as_raw_fd(), id as u32, value) })
    }
}

fn check(result: c_int) -> Result<(), ObsbotError> {
    if result < 0 {
        Err(io::Error::from_raw_os_error(-result).into())
    } else {
        Ok(())
    }
}
