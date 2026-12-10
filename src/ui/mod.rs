use adw::prelude::*;
use gtk::glib;

mod controls;
mod defaults;
mod settings;
mod tab_actions;
mod vendor_view;

pub fn run() -> glib::ExitCode {
    let app = adw::Application::builder()
        .application_id("io.github.obsbot_meet_se")
        .build();
    app.connect_activate(settings::present);
    app.run()
}
