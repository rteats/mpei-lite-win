#![windows_subsystem = "windows"]

mod ui;
mod work;

fn main() {
    if !ui::run() {
        ui::show_startup_error();
        std::process::exit(1);
    }
}
