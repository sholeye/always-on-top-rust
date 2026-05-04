//! `sticky` — toggle Always-On-Top via a global hotkey, with border overlays
//! and a graphical Options window.
//!
//! ## Threads
//!
//! * **Main thread** — runs the egui Options window via `eframe`. eframe (and
//!   the underlying winit) requires the OS-mandated UI thread on Windows, so
//!   the Options window must live here.
//! * **Controller thread** — runs the Win32 message loop, owns the global
//!   hotkey and the per-window overlays.
//! * **File-watcher thread** — spawned by `notify`; reloads `config.json`
//!   when edited externally.
//!
//! All three communicate exclusively through `SharedConfig`
//! (`Arc<RwLock<Config>>` + version counter).

#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
// In release builds on Windows we use the `windows` subsystem so no console
// pops up. In debug builds we keep the console so logs are visible.

mod app;
mod config;
mod core;
mod overlay;
mod platform;
mod runtime;
mod ui;

use app::controller::Controller;

fn main() {
    env_logger::Builder::from_env(
        env_logger::Env::default().default_filter_or("info"),
    )
    .format_timestamp_millis()
    .init();

    #[cfg(not(windows))]
    {
        eprintln!("sticky is a Windows-only utility.");
        std::process::exit(1);
    }

    #[cfg(windows)]
    {
        // 1. Load (or seed) the on-disk config and stash a process-wide
        //    handle so the renderer can read it from inside Win32 callbacks.
        let cfg_path = config::default_config_path();
        log::info!("Config file: {}", cfg_path.display());
        let shared = config::SharedConfig::load_or_default(cfg_path);
        runtime::install_config(shared.clone());

        // 2. Watch the config file for external edits. The returned watcher
        //    must be kept alive for the duration of the program.
        let _watcher = config::watcher::spawn(shared.clone());

        // 3. Start the Win32 controller on its own thread. We move a clone
        //    of `shared` in; the controller polls its version counter every
        //    timer tick to detect hotkey changes.
        let shared_for_ctrl = shared.clone();
        let _controller_thread = std::thread::Builder::new()
            .name("sticky-controller".into())
            .spawn(move || match Controller::new(shared_for_ctrl) {
                Ok(mut ctrl) => ctrl.run(),
                Err(e) => log::error!("Controller failed to start: {e}"),
            })
            .expect("spawn controller thread");

        // 4. Run the egui Options window on the main thread. eframe takes
        //    over the main thread until the user closes the window; when it
        //    returns we exit the process (the controller thread is daemon-
        //    style and is torn down with us).
        if let Err(e) = ui::options_window::run(shared) {
            log::error!("Options window failed: {e}");
            std::process::exit(1);
        }
    }
}
