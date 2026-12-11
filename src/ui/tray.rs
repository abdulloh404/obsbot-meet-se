use std::{
    cell::RefCell,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
};

use adw::prelude::*;
use gtk::{
    gdk_pixbuf::{InterpType, Pixbuf},
    gio, glib,
};
use ksni::{blocking::TrayMethods, menu::StandardItem};

use super::APP_ID;

const ICON_SIZES: [i32; 6] = [16, 22, 24, 32, 48, 64];
const ICON_PNG: &[u8] = include_bytes!("../../assets/icon/icon.png");

pub(super) fn start(app: &adw::Application) {
    let pixmaps = match load_pixmaps() {
        Ok(pixmaps) => pixmaps,
        Err(error) => {
            eprintln!("Could not load the OBSBOT tray icon: {error}");
            return;
        }
    };

    let availability = gio::SimpleAction::new("tray-availability", Some(glib::VariantTy::BOOLEAN));
    let hold = Rc::new(RefCell::new(None));
    let available_hold = Rc::clone(&hold);
    let application = app.downgrade();
    availability.connect_activate(move |_, parameter| {
        let Some(online) = parameter.and_then(glib::Variant::get::<bool>) else {
            return;
        };
        let mut hold = available_hold.borrow_mut();
        if online {
            if let Some(app) = application.upgrade() {
                hold.get_or_insert_with(|| app.hold());
            }
        } else {
            hold.take();
        }
    });

    let watcher = Watcher {
        availability: availability.downgrade().into(),
        online: Arc::new(AtomicBool::new(true)),
    };
    let tray = Indicator {
        app: app.downgrade().into(),
        watcher: watcher.clone(),
        pixmaps,
    };
    let (stop, stop_requested) = mpsc::channel();
    if let Err(error) = thread::Builder::new()
        .name("obsbot-tray".to_owned())
        .spawn(move || match tray.spawn() {
            Ok(handle) => {
                watcher.publish();
                let _ = stop_requested.recv();
                handle.shutdown().wait();
            }
            Err(error) => eprintln!("OBSBOT tray unavailable: {error}"),
        })
    {
        eprintln!("Could not start the OBSBOT tray worker: {error}");
        return;
    }

    app.connect_shutdown(move |_| {
        availability.set_enabled(false);
        hold.borrow_mut().take();
        let _ = stop.send(());
    });
}

fn load_pixmaps() -> Result<Vec<ksni::Icon>, glib::Error> {
    let stream = gio::MemoryInputStream::from_bytes(&glib::Bytes::from_static(ICON_PNG));
    let source = Pixbuf::from_stream(&stream, None::<&gio::Cancellable>)?;
    Ok(ICON_SIZES
        .into_iter()
        .filter_map(|size| {
            let pixbuf = source.scale_simple(size, size, InterpType::Hyper)?;
            let pixels = pixbuf.read_pixel_bytes();
            let channels = pixbuf.n_channels() as usize;
            let radius = f64::from(size) * 0.24;
            let far_edge = f64::from(size) - radius;
            let mut data = Vec::with_capacity((size * size * 4) as usize);
            for (y, row) in pixels.chunks(pixbuf.rowstride() as usize).enumerate() {
                let y = y as f64 + 0.5;
                let dy = y - y.clamp(radius, far_edge);
                for (x, pixel) in row.chunks_exact(channels).take(size as usize).enumerate() {
                    let x = x as f64 + 0.5;
                    let dx = x - x.clamp(radius, far_edge);
                    let coverage = (radius + 0.5 - dx.hypot(dy)).clamp(0.0, 1.0);
                    let alpha = f64::from(pixel.get(3).copied().unwrap_or(255));
                    data.extend_from_slice(&[
                        (alpha * coverage).round() as u8,
                        pixel[0],
                        pixel[1],
                        pixel[2],
                    ]);
                }
            }
            Some(ksni::Icon {
                width: size,
                height: size,
                data,
            })
        })
        .collect())
}

#[derive(Clone)]
struct Watcher {
    availability: glib::SendWeakRef<gio::SimpleAction>,
    online: Arc<AtomicBool>,
}

impl Watcher {
    fn publish(&self) {
        let watcher = self.clone();
        glib::idle_add_once(move || {
            if let Some(availability) = watcher.availability.upgrade() {
                availability.activate(Some(&watcher.online.load(Ordering::Relaxed).to_variant()));
            }
        });
    }

    fn set_online(&self, online: bool) {
        self.online.store(online, Ordering::Relaxed);
        self.publish();
    }
}

struct Indicator {
    app: glib::SendWeakRef<adw::Application>,
    watcher: Watcher,
    pixmaps: Vec<ksni::Icon>,
}

impl Indicator {
    fn dispatch(&self, action: fn(&adw::Application)) {
        let app = self.app.clone();
        glib::idle_add_once(move || {
            if let Some(app) = app.upgrade() {
                action(&app);
            }
        });
    }
}

impl ksni::Tray for Indicator {
    fn id(&self) -> String {
        APP_ID.to_owned()
    }

    fn title(&self) -> String {
        "OBSBOT Meet SE".to_owned()
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        self.pixmaps.clone()
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        self.dispatch(adw::Application::activate);
    }

    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        vec![
            StandardItem {
                label: "Open Settings".to_owned(),
                activate: Box::new(|tray: &mut Self| tray.dispatch(adw::Application::activate)),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: "Quit".to_owned(),
                activate: Box::new(|tray: &mut Self| tray.dispatch(quit)),
                ..Default::default()
            }
            .into(),
        ]
    }

    fn watcher_online(&self) {
        self.watcher.set_online(true);
    }

    fn watcher_offline(&self, _reason: ksni::OfflineReason) -> bool {
        self.watcher.set_online(false);
        true
    }
}

fn quit(app: &adw::Application) {
    for window in app.windows() {
        window.close();
    }
    if let Some(window) = app.windows().first() {
        window.present();
    } else {
        app.quit();
    }
}
