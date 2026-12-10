#![cfg_attr(not(test), windows_subsystem = "windows")]
mod app;
mod data;
mod services;
mod updater;

fn main() {
    // WebView2 reads this when its controller is created, before Wry applies its color.
    std::env::set_var("WEBVIEW2_DEFAULT_BACKGROUND_COLOR", "FF222222");
    if let Err(error) = app::run() {
        rfd::MessageDialog::new()
            .set_title("Definitive SMR Launcher")
            .set_description(format!("{error:#}"))
            .set_level(rfd::MessageLevel::Error)
            .show();
        std::process::exit(1);
    }
}

mod migration;
mod piper;
#[cfg(test)]
mod tests;
