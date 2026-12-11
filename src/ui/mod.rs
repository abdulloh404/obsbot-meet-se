use adw::prelude::*;
use gtk::glib;

mod controls;
mod defaults;
mod settings;
mod tab_actions;
mod tray;
mod vendor_view;

const APP_ID: &str = "io.github.obsbot_meet_se";

pub fn run() -> glib::ExitCode {
    let app = adw::Application::builder().application_id(APP_ID).build();
    app.connect_startup(|app| {
        gtk::Window::set_default_icon_name(APP_ID);
        tray::start(app);
    });
    app.connect_activate(settings::present);
    app.run()
}
