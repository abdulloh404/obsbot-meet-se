use std::{
    cell::Cell,
    fs,
    os::unix::fs::{FileTypeExt, MetadataExt},
    rc::Rc,
    sync::mpsc,
    thread,
};

use futures_channel::oneshot;
use gtk::{gdk, gio, glib, prelude::*};
use serde_json::{Value, json};
use webkit2gtk::{
    CacheModel, NavigationPolicyDecision, NavigationPolicyDecisionExt, PolicyDecisionExt,
    PolicyDecisionType, SecurityManagerExt, URISchemeRequest, URISchemeRequestExt,
    UserContentInjectedFrames, UserContentManager, UserContentManagerExt, UserScript,
    UserScriptInjectionTime, WebContext, WebContextExt, WebView, WebViewExt,
};

mod controls;
mod preview;
mod tray;

const APP_ID: &str = "io.github.obsbot_meet_se";
const APP_URI: &str = "obsbot://app/";
const INDEX: &[u8] = include_bytes!("../../frontend/index.html");
const JAVASCRIPT: &[u8] = include_bytes!("../../frontend/dist/app.js");
const STYLES: &[u8] = include_bytes!("../../frontend/dist/app.css");

type Reply = Result<Value, String>;

struct Task {
    command: String,
    payload: Value,
    reply: oneshot::Sender<Reply>,
}

#[derive(PartialEq, Eq)]
struct CameraNode {
    filesystem: u64,
    inode: u64,
    device: u64,
}

struct Host {
    preview: preview::Preview,
    tasks: mpsc::Sender<Task>,
    pending: Cell<bool>,
    writes: Cell<usize>,
    visible: Cell<bool>,
    preview_generation: Cell<u64>,
}

pub fn run() -> glib::ExitCode {
    let app = gtk::Application::builder().application_id(APP_ID).build();
    app.connect_startup(|app| {
        gtk::Window::set_default_icon_name(APP_ID);
        if let Some(settings) = gtk::Settings::default() {
            settings.set_gtk_application_prefer_dark_theme(true);
        }
        tray::start(app);
    });
    app.connect_activate(present);
    app.run()
}

fn present(app: &gtk::Application) {
    if let Some(window) = app.active_window() {
        window.present();
        return;
    }

    let window = gtk::ApplicationWindow::builder()
        .application(app)
        .title("OBSBOT Meet SE")
        .default_width(1220)
        .default_height(780)
        .build();
    window.set_size_request(390, 480);

    let (tasks, receiver) = mpsc::channel::<Task>();
    if let Err(error) = thread::Builder::new()
        .name("obsbot-controls".into())
        .spawn(move || {
            let mut selected = None;
            while let Ok(task) = receiver.recv() {
                let _ =
                    task.reply
                        .send(run_camera_task(&task.command, &task.payload, &mut selected));
            }
        })
    {
        let message = gtk::Label::new(Some(&format!("Could not start camera controls. {error}")));
        window.add(&message);
        window.show_all();
        return;
    }

    let host = Rc::new(Host {
        preview: preview::Preview::default(),
        tasks,
        pending: Cell::new(false),
        writes: Cell::new(0),
        visible: Cell::new(true),
        preview_generation: Cell::new(0),
    });

    let context = WebContext::new_ephemeral();
    context.set_cache_model(CacheModel::DocumentViewer);
    if let Some(security) = context.security_manager() {
        security.register_uri_scheme_as_secure("obsbot");
        security.register_uri_scheme_as_display_isolated("obsbot");
    }
    let preview = host.preview.clone();
    context.register_uri_scheme("obsbot", move |request| serve(request, &preview));

    let manager = UserContentManager::new();
    let view = WebView::builder()
        .web_context(&context)
        .user_content_manager(&manager)
        .build();
    view.set_background_color(&gdk::RGBA::new(0.043, 0.043, 0.051, 1.0));
    view.connect_decide_policy(|_, decision, kind| {
        match kind {
            PolicyDecisionType::NavigationAction => {
                let allowed = decision
                    .downcast_ref::<NavigationPolicyDecision>()
                    .and_then(NavigationPolicyDecisionExt::navigation_action)
                    .and_then(|action| action.request())
                    .and_then(|request| webkit2gtk::URIRequestExt::uri(&request))
                    .is_some_and(|uri| uri.as_str() == APP_URI);
                if allowed {
                    return false;
                }
            }
            PolicyDecisionType::NewWindowAction => {}
            _ => return false,
        }
        decision.ignore();
        true
    });

    let bridge_view = view.downgrade();
    let bridge_host = Rc::clone(&host);
    manager.connect_script_message_received(Some("camera"), move |_, message| {
        let Some(view) = bridge_view.upgrade() else {
            return;
        };
        if view.uri().as_deref() != Some(APP_URI) {
            return;
        }
        let Some(message) = message.js_value() else {
            return;
        };
        let Ok(message) = serde_json::from_str::<Value>(&message.to_string()) else {
            return;
        };
        if let Some(id) = message["id"].as_u64() {
            let command = message["command"].as_str().unwrap_or("");
            bridge_host.request(&view, id, command, message["payload"].clone());
        }
    });
    manager.register_script_message_handler("camera");
    manager.add_script(&UserScript::new(
        include_str!("bridge.js"),
        UserContentInjectedFrames::TopFrame,
        UserScriptInjectionTime::Start,
        &["obsbot://app/*"],
        &[],
    ));

    let close_host = Rc::clone(&host);
    let close_view = view.downgrade();
    window.connect_delete_event(move |_, _| {
        if close_host.pending.get() || close_host.writes.get() != 0 {
            if let Some(view) = close_view.upgrade() {
                notify(&view, "camera-close-blocked");
            }
            glib::Propagation::Stop
        } else {
            close_host.stop_preview();
            glib::Propagation::Proceed
        }
    });

    let state_host = Rc::clone(&host);
    let state_view = view.downgrade();
    window.connect_window_state_event(move |_, event| {
        if event.changed_mask().contains(gdk::WindowState::ICONIFIED) {
            let visible = !event
                .new_window_state()
                .contains(gdk::WindowState::ICONIFIED);
            state_host.visible.set(visible);
            if !visible {
                state_host.stop_preview();
            }
            if let Some(view) = state_view.upgrade() {
                notify(
                    &view,
                    if visible {
                        "camera-shown"
                    } else {
                        "camera-hidden"
                    },
                );
            }
        }
        glib::Propagation::Proceed
    });

    let exit_host = Rc::clone(&host);
    window.connect_destroy(move |_| {
        exit_host.visible.set(false);
        exit_host.stop_preview();
    });
    view.connect_web_process_terminated(move |_, _| {
        host.visible.set(false);
        host.pending.set(false);
        host.stop_preview();
    });

    window.add(&view);
    view.load_uri(APP_URI);
    window.show_all();
}

impl Host {
    fn stop_preview(&self) {
        self.preview_generation
            .update(|value| value.wrapping_add(1));
        self.preview.stop();
    }

    fn request(self: &Rc<Self>, view: &WebView, id: u64, command: &str, payload: Value) {
        let immediate = match command {
            "devices" | "read" | "write" | "preview-start" => {
                self.queue(view, id, command, payload);
                return;
            }
            "pending" => {
                self.pending
                    .set(payload["pending"].as_bool().unwrap_or(false));
                Ok(Value::Null)
            }
            "preview-status" => Ok(self.preview.status()),
            "preview-stop" => {
                self.stop_preview();
                Ok(Value::Null)
            }
            _ => Err("This camera action is unavailable.".into()),
        };
        reply(view, id, immediate);
    }

    fn queue(self: &Rc<Self>, view: &WebView, id: u64, command: &str, payload: Value) {
        let start = command == "preview-start";
        let write = command == "write";
        if start {
            self.stop_preview();
        }
        let generation = self.preview_generation.get();
        let path = start.then(|| payload["path"].as_str().unwrap_or_default().to_owned());
        let (sender, receiver) = oneshot::channel();
        if self
            .tasks
            .send(Task {
                command: command.into(),
                payload,
                reply: sender,
            })
            .is_err()
        {
            reply(view, id, Err("The camera controls are unavailable.".into()));
            return;
        }
        if write {
            self.writes.update(|count| count + 1);
        }

        let view = view.downgrade();
        let host = Rc::clone(self);
        glib::MainContext::default().spawn_local(async move {
            let mut result = receiver
                .await
                .unwrap_or_else(|_| Err("The camera request was interrupted.".into()));
            if write {
                host.writes.update(|count| count - 1);
            }
            if let (Ok(_), Some(path)) = (&result, path)
                && host.visible.get()
                && host.preview_generation.get() == generation
            {
                result = host.preview.start(&path).map(|()| Value::Null);
            }
            if let Some(view) = view.upgrade() {
                reply(&view, id, result);
            }
        });
    }
}

fn run_camera_task(
    command: &str,
    payload: &Value,
    selected: &mut Option<(String, CameraNode)>,
) -> Reply {
    if command == "devices" {
        let devices = controls::list()?;
        *selected = None;
        return Ok(devices);
    }

    let path = field(payload, "path")?;
    let node = camera_node(path)?;
    match selected {
        Some((previous_path, previous_node)) if previous_path == path => {
            if *previous_node != node {
                return Err("This video device changed. Select Refresh to scan again.".into());
            }
        }
        _ if command == "read" => *selected = Some((path.into(), node)),
        _ => return Err("Select a camera before changing its settings or preview.".into()),
    }

    match command {
        "read" => controls::read(path),
        "write" => controls::write(path, field(payload, "id")?, field(payload, "value")?),
        "preview-start" => controls::validate_device(path).map(|()| Value::Null),
        _ => Err("This camera action is unavailable.".into()),
    }
}

fn camera_node(path: &str) -> Result<CameraNode, String> {
    if !path
        .strip_prefix("/dev/video")
        .is_some_and(|suffix| suffix.parse::<u32>().is_ok())
    {
        return Err("Select an available camera.".into());
    }
    let metadata =
        fs::metadata(path).map_err(|error| format!("Could not find the camera. {error}"))?;
    if !metadata.file_type().is_char_device() {
        return Err("Select an available camera.".into());
    }
    Ok(CameraNode {
        filesystem: metadata.dev(),
        inode: metadata.ino(),
        device: metadata.rdev(),
    })
}

fn field<'a>(payload: &'a Value, name: &str) -> Result<&'a str, String> {
    payload[name]
        .as_str()
        .ok_or_else(|| format!("Missing camera request field {name}."))
}

fn reply(view: &WebView, id: u64, result: Reply) {
    let payload = match result {
        Ok(value) => json!({ "value": value }),
        Err(error) => json!({ "error": error }),
    };
    evaluate(view, &format!("window.cameraReply?.({id}, {payload})"));
}

fn notify(view: &WebView, event: &str) {
    evaluate(
        view,
        &format!("window.dispatchEvent(new Event({}))", json!(event)),
    );
}

fn evaluate(view: &WebView, script: &str) {
    view.evaluate_javascript(script, None, None, gio::Cancellable::NONE, |_| {});
}

fn serve(request: &URISchemeRequest, preview: &preview::Preview) {
    let asset = request
        .uri()
        .filter(|uri| uri.starts_with(APP_URI))
        .and_then(|_| {
            Some(match request.path().as_deref()? {
                "/" => (glib::Bytes::from_static(INDEX), "text/html; charset=utf-8"),
                "/app.js" => (
                    glib::Bytes::from_static(JAVASCRIPT),
                    "application/javascript",
                ),
                "/app.css" => (glib::Bytes::from_static(STYLES), "text/css"),
                "/preview.jpg" => (glib::Bytes::from_owned(preview.frame()?), "image/jpeg"),
                _ => return None,
            })
        });
    if let Some((bytes, content_type)) = asset {
        let input = gio::MemoryInputStream::from_bytes(&bytes);
        request.finish(&input, bytes.len() as i64, Some(content_type));
    } else {
        request.finish_error(&mut glib::Error::new(
            gio::IOErrorEnum::NotFound,
            "This camera resource is unavailable.",
        ));
    }
}
