#![windows_subsystem = "windows"]

#[cfg(windows)]
mod bars_browser_profile;
#[cfg(windows)]
mod bars_browser_state;
mod bars_journal;
mod bars_private;
mod bars_work;
mod schedule_work;
mod ui;
mod work;

fn main() {
    if !ui::run() {
        ui::show_startup_error();
        std::process::exit(1);
    }
}
