mod camera;
mod desktop;
mod obsbot;

fn main() -> gtk::glib::ExitCode {
    desktop::run()
}
