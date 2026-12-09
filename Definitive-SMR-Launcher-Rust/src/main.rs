#![cfg_attr(not(test), windows_subsystem = "windows")]
mod app;
mod data;
mod services;
mod updater;

fn main() {
    if let Err(error) = app::run() {
        rfd::MessageDialog::new()
            .set_title("Definitive SMR Launcher")
            .set_description(format!("{error:#}"))
            .set_level(rfd::MessageLevel::Error)
            .show();
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests;
