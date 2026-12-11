use std::io::{self, BufRead, BufReader, Read};
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

const CAPTURE_TIMEOUT: Duration = Duration::from_secs(10);
const CAPTURE_POLL_INTERVAL: Duration = Duration::from_millis(50);
const MAX_FRAME_BYTES: usize = 4 * 1024 * 1024;
const MAX_HEADER_BYTES: u64 = 1024;
const MAX_DIAGNOSTIC_BYTES: usize = 4096;

#[derive(Clone, Default)]
pub(super) struct Preview(Arc<Controller>);

#[derive(Default)]
struct Controller {
    shared: Arc<Mutex<CaptureState>>,
}

#[derive(Default)]
struct CaptureState {
    generation: u64,
    path: Option<String>,
    worker_active: bool,
    sequence: u64,
    status: Status,
}

#[derive(Default)]
enum Status {
    #[default]
    Stopped,
    Starting,
    Ready {
        frame: Arc<[u8]>,
        dimensions: Option<(u16, u16)>,
        received_at: Instant,
    },
    Error(String),
}

impl Preview {
    pub(super) fn start(&self, path: &str) -> Result<(), String> {
        let mut state = self.0.shared.lock().unwrap();
        if state.path.as_deref() == Some(path) {
            return Ok(());
        }
        state.generation = state.generation.wrapping_add(1);
        state.path = Some(path.to_owned());
        state.status = Status::Starting;
        if !state.worker_active {
            let shared = Arc::clone(&self.0.shared);
            if let Err(error) = thread::Builder::new()
                .name("camera-preview".to_owned())
                .spawn(move || run_capture_queue(&shared))
            {
                let message = format!("Could not start the camera preview · {error}");
                state.path = None;
                state.status = Status::Error(message.clone());
                return Err(message);
            }
            state.worker_active = true;
        }
        Ok(())
    }

    pub(super) fn stop(&self) {
        self.0.stop();
    }

    pub(super) fn status(&self) -> Value {
        let state = self.0.shared.lock().unwrap();
        let (status, error, dimensions) = match &state.status {
            Status::Stopped => ("stopped", None, None),
            Status::Starting => ("starting", None, None),
            Status::Ready { dimensions, .. } => ("ready", None, *dimensions),
            Status::Error(error) => ("error", Some(error.as_str()), None),
        };
        json!({
            "state": status,
            "sequence": state.sequence,
            "error": error,
            "width": dimensions.map(|(width, _)| width),
            "height": dimensions.map(|(_, height)| height),
        })
    }

    pub(super) fn frame(&self) -> Option<Arc<[u8]>> {
        match &self.0.shared.lock().unwrap().status {
            Status::Ready { frame, .. } => Some(Arc::clone(frame)),
            _ => None,
        }
    }
}

impl Controller {
    fn stop(&self) {
        let mut state = self.shared.lock().unwrap();
        state.generation = state.generation.wrapping_add(1);
        state.path = None;
        state.status = Status::Stopped;
    }
}

impl Drop for Controller {
    fn drop(&mut self) {
        self.stop();
    }
}

fn run_capture_queue(shared: &Mutex<CaptureState>) {
    loop {
        let (path, generation) = {
            let mut state = shared.lock().unwrap();
            let Some(path) = state.path.clone() else {
                state.worker_active = false;
                return;
            };
            (path, state.generation)
        };
        // Reap the old capture before starting another one against the device.
        if let Err(error) = capture(shared, generation, &path) {
            let mut state = shared.lock().unwrap();
            if state.generation == generation {
                state.path = None;
                state.status = Status::Error(error);
            }
        }
    }
}

struct CaptureProcess(Child);

impl CaptureProcess {
    fn start(path: &str) -> io::Result<Self> {
        let mut command = Command::new("ffmpeg");
        command
            .args([
                "-nostdin",
                "-hide_banner",
                "-loglevel",
                "error",
                "-filter_threads",
                "1",
                "-f",
                "v4l2",
                "-i",
            ])
            .arg(path)
            .args([
                "-an",
                "-vf",
                "fps=24,scale=960:540:force_original_aspect_ratio=decrease:force_divisible_by=2",
                "-c:v",
                "mjpeg",
                "-threads",
                "1",
                "-q:v",
                "5",
                "-flush_packets",
                "1",
                "-f",
                "mpjpeg",
                "pipe:1",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        let app_pid = std::process::id();
        // The app can exit before the worker finishes shutting down the camera.
        // Only call async-signal-safe operations between fork and exec.
        unsafe {
            command.pre_exec(move || {
                if libc::prctl(
                    libc::PR_SET_PDEATHSIG,
                    libc::SIGKILL as libc::c_ulong,
                    0 as libc::c_ulong,
                    0 as libc::c_ulong,
                    0 as libc::c_ulong,
                ) == -1
                {
                    return Err(io::Error::last_os_error());
                }
                if libc::getppid() as u32 != app_pid {
                    return Err(io::Error::from_raw_os_error(libc::ECHILD));
                }
                Ok(())
            });
        }
        command.spawn().map(Self)
    }
}

impl Drop for CaptureProcess {
    fn drop(&mut self) {
        if !matches!(self.0.try_wait(), Ok(Some(_))) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

fn capture(shared: &Mutex<CaptureState>, generation: u64, path: &str) -> Result<(), String> {
    thread::scope(|scope| {
        let mut process = CaptureProcess::start(path).map_err(|error| {
            if error.kind() == io::ErrorKind::NotFound {
                "Install FFmpeg to use live preview.".to_owned()
            } else {
                format!("Could not start FFmpeg · {error}")
            }
        })?;
        let stdout = process.0.stdout.take().unwrap();
        let stderr = process.0.stderr.take().unwrap();
        let frames = thread::Builder::new()
            .name("camera-preview-images".to_owned())
            .spawn_scoped(scope, move || read_frames(stdout, shared, generation))
            .map_err(|error| format!("Could not read the camera preview · {error}"))?;
        let diagnostics = thread::Builder::new()
            .name("camera-preview-errors".to_owned())
            .spawn_scoped(scope, move || read_diagnostics(stderr))
            .map_err(|error| format!("Could not read FFmpeg diagnostics · {error}"))?;

        let outcome = wait_for_capture(shared, generation, &mut process.0, || frames.is_finished());
        drop(process);
        let frame_error = frames.join().ok().and_then(Result::err);
        let diagnostics = diagnostics.join().unwrap_or_default();
        outcome.map_err(|error| describe_error(error, &diagnostics, frame_error))
    })
}

fn wait_for_capture(
    shared: &Mutex<CaptureState>,
    generation: u64,
    child: &mut Child,
    reader_finished: impl Fn() -> bool,
) -> Result<(), String> {
    let started_at = Instant::now();
    loop {
        let (received_frame, last_frame_at) = {
            let state = shared.lock().unwrap();
            if state.generation != generation {
                return Ok(());
            }
            match &state.status {
                Status::Ready { received_at, .. } => (true, *received_at),
                _ => (false, started_at),
            }
        };
        if child
            .try_wait()
            .map_err(|error| error.to_string())?
            .is_some()
            || reader_finished()
        {
            return Err("The camera preview ended.".to_owned());
        }
        if last_frame_at.elapsed() >= CAPTURE_TIMEOUT {
            return Err(if received_frame {
                "The camera stopped sending video.".to_owned()
            } else {
                "The camera did not send a video frame.".to_owned()
            });
        }
        thread::sleep(CAPTURE_POLL_INTERVAL);
    }
}

fn read_frames(stdout: impl Read, shared: &Mutex<CaptureState>, generation: u64) -> io::Result<()> {
    let mut reader = BufReader::new(stdout);
    let mut line = Vec::new();
    match read_header(&mut reader, &mut line)? {
        None => return Ok(()),
        Some(b"--ffmpeg") => (),
        _ => return Err(io::Error::other("Invalid preview boundary")),
    }
    while let Some(content_type) = read_header(&mut reader, &mut line)? {
        if !content_type.eq_ignore_ascii_case(b"Content-Type: image/jpeg") {
            return Err(io::Error::other("Invalid preview content type"));
        }
        let length = read_header(&mut reader, &mut line)?
            .and_then(|header| std::str::from_utf8(header).ok())
            .and_then(|header| header.split_once(':'))
            .filter(|(key, _)| key.eq_ignore_ascii_case("Content-Length"))
            .and_then(|(_, value)| value.trim().parse::<usize>().ok())
            .filter(|size| (4..=MAX_FRAME_BYTES).contains(size))
            .ok_or_else(|| io::Error::other("Invalid preview frame size"))?;
        if read_header(&mut reader, &mut line)? != Some(b"".as_slice()) {
            return Err(io::Error::other("Invalid preview header"));
        }

        let mut frame = vec![0; length];
        reader.read_exact(&mut frame)?;
        if !frame.starts_with(&[0xff, 0xd8]) || !frame.ends_with(&[0xff, 0xd9]) {
            return Err(io::Error::other("Invalid preview JPEG"));
        }
        let dimensions = jpeg_dimensions(&frame);
        let frame = frame.into();
        {
            let mut state = shared.lock().unwrap();
            if state.generation != generation {
                return Ok(());
            }
            state.sequence = state.sequence.wrapping_add(1);
            state.status = Status::Ready {
                frame,
                dimensions,
                received_at: Instant::now(),
            };
        }
        if read_header(&mut reader, &mut line)? != Some(b"".as_slice())
            || read_header(&mut reader, &mut line)? != Some(b"--ffmpeg".as_slice())
        {
            return Err(io::Error::other("Invalid preview boundary"));
        }
    }
    Ok(())
}

fn read_header<'a>(
    reader: &mut impl BufRead,
    line: &'a mut Vec<u8>,
) -> io::Result<Option<&'a [u8]>> {
    line.clear();
    if reader.take(MAX_HEADER_BYTES).read_until(b'\n', line)? == 0 {
        return Ok(None);
    }
    let line = line
        .strip_suffix(b"\n")
        .ok_or_else(|| io::Error::other("Incomplete preview header"))?;
    Ok(Some(line.strip_suffix(b"\r").unwrap_or(line)))
}

fn jpeg_dimensions(frame: &[u8]) -> Option<(u16, u16)> {
    let mut rest = frame.get(2..)?;
    while rest.first() == Some(&0xff) {
        let marker = rest.iter().position(|byte| *byte != 0xff)?;
        let kind = rest[marker];
        if matches!(kind, 0xd9 | 0xda) {
            break;
        }
        rest = rest.get(marker + 1..)?;
        let length = usize::from(u16::from_be_bytes(rest.get(..2)?.try_into().ok()?));
        if length < 2 {
            break;
        }
        if matches!(kind, 0xc0..=0xc3 | 0xc5..=0xc7 | 0xc9..=0xcb | 0xcd..=0xcf) && length >= 7 {
            let height = u16::from_be_bytes(rest.get(3..5)?.try_into().ok()?);
            let width = u16::from_be_bytes(rest.get(5..7)?.try_into().ok()?);
            return (width > 0 && height > 0).then_some((width, height));
        }
        rest = rest.get(length..)?;
    }
    None
}

fn read_diagnostics(mut stderr: impl Read) -> Vec<u8> {
    let mut output = Vec::new();
    let mut chunk = [0; 1024];
    while let Ok(count) = stderr.read(&mut chunk) {
        if count == 0 {
            break;
        }
        let remaining = MAX_DIAGNOSTIC_BYTES - output.len();
        output.extend_from_slice(&chunk[..count.min(remaining)]);
    }
    output
}

fn describe_error(message: String, diagnostics: &[u8], frame_error: Option<io::Error>) -> String {
    let diagnostics = String::from_utf8_lossy(diagnostics);
    if diagnostics.contains("Device or resource busy") {
        return "The camera is busy. Close other apps using it, then try again.".to_owned();
    }
    if diagnostics.contains("Permission denied") {
        return "Allow access to the selected video device, then try again.".to_owned();
    }
    if let Some(detail) = diagnostics
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
    {
        let detail: String = detail.chars().take(240).collect();
        return format!("{message} {detail}");
    }
    if let Some(error) = frame_error.filter(|error| error.kind() != io::ErrorKind::UnexpectedEof) {
        return format!("{message} {error}");
    }
    message
}
