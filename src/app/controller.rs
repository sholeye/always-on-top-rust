//! Application controller — wires Win32 messages to state changes.
//!
//! Owns:
//!   * the global hotkey registration (re-registered on config changes),
//!   * the message loop,
//!   * the refresh timer driving overlay tracking + cleanup.
//!
//! Runs on its own thread. The egui Options window runs on the main thread
//! and communicates exclusively through `SharedConfig`.

use crate::config::SharedConfig;
use crate::core::hotkey::Hotkey;
use crate::core::state::StateManager;
use crate::core::window;
use crate::platform::win32::{self, fmt_hwnd, HotkeyMods, Win32Result};

/// Hotkey IDs. Any unique non-zero `i32` works; the toggle hotkey's
/// configuration changes but its ID never does.
const HK_TOGGLE: i32 = 1;
const HK_QUIT: i32 = 2;

/// Quit hotkey is fixed (intentionally not configurable — it must always be
/// available as an emergency exit).
const QUIT_VK: u32 = b'Q' as u32;

/// Thread-timer ID and period. ~30 ms (~33 fps) is smooth enough that the
/// border visibly tracks dragging without burning CPU.
const REFRESH_TIMER_ID: usize = 0xC0FFEE;
const REFRESH_PERIOD_MS: u32 = 30;

pub struct Controller {
    state: StateManager,
    config: SharedConfig,
    /// Currently registered toggle hotkey. `None` only between drop + new
    /// during a re-registration (or if registration failed at startup).
    toggle: Option<Hotkey>,
    /// Config version reflected by `toggle`. When `config.version()` differs
    /// we drop and re-register the hotkey on the next timer tick.
    toggle_version: u64,
    _quit: Hotkey,
    timer_installed: bool,
}

impl Controller {
    pub fn new(config: SharedConfig) -> Win32Result<Self> {
        // Quit hotkey: fixed Ctrl+Alt+Q. Registered first because losing it
        // would leave the user without an exit path.
        let quit = Hotkey::register(HK_QUIT, HotkeyMods::ctrl_alt(), QUIT_VK)?;

        // Toggle hotkey: read from config.
        let snapshot = config.snapshot();
        let toggle = Self::register_toggle(&snapshot)?;
        let toggle_version = config.version();
        log::info!(
            "Hotkeys ready: toggle = {} + {}, quit = Ctrl+Alt+Q",
            snapshot.hotkey.mods.label(),
            crate::config::vk_label(snapshot.hotkey.vk),
        );

        // Timer that drives the periodic follow + cleanup pass without a
        // busy-wait. `GetMessageW` blocks until the timer (or another
        // message) fires.
        let timer_installed = match win32::install_thread_timer(REFRESH_TIMER_ID, REFRESH_PERIOD_MS)
        {
            Ok(()) => true,
            Err(e) => {
                log::warn!(
                    "Could not install refresh timer ({e}); overlays will only update on hotkey events"
                );
                false
            }
        };

        Ok(Self {
            state: StateManager::new(),
            config,
            toggle: Some(toggle),
            toggle_version,
            _quit: quit,
            timer_installed,
        })
    }

    /// Helper: register the toggle hotkey from a snapshot.
    fn register_toggle(snapshot: &crate::config::Config) -> Win32Result<Hotkey> {
        let m = snapshot.hotkey.mods;
        let mods = HotkeyMods::from_bools(m.ctrl, m.alt, m.shift, m.win);
        Hotkey::register(HK_TOGGLE, mods, snapshot.hotkey.vk)
    }

    /// Re-register the toggle hotkey after a config change. We always drop
    /// the old registration *before* registering the new one (Win32
    /// `RegisterHotKey` will fail with `ERROR_HOTKEY_ALREADY_REGISTERED` if
    /// the same combination is held twice in the process).
    fn maybe_refresh_hotkey(&mut self) {
        let current_version = self.config.version();
        if current_version == self.toggle_version {
            return;
        }
        let snapshot = self.config.snapshot();
        // Drop old first.
        self.toggle = None;
        match Self::register_toggle(&snapshot) {
            Ok(h) => {
                self.toggle = Some(h);
                self.toggle_version = current_version;
                log::info!(
                    "Hotkey re-registered: {} + {}",
                    snapshot.hotkey.mods.label(),
                    crate::config::vk_label(snapshot.hotkey.vk),
                );
            }
            Err(e) => {
                log::error!("Failed to re-register hotkey: {e}");
                // Retry on next change — keep `toggle_version` as-is so we
                // try again immediately on the next config bump.
            }
        }
    }

    /// Run the Win32 message loop until WM_QUIT is posted.
    pub fn run(&mut self) {
        while let Some(msg) = win32::next_message() {
            match msg.message() {
                win32::WM_HOTKEY => {
                    let id = msg.wparam() as i32;
                    self.handle_hotkey(id);
                    self.state.refresh();
                }
                win32::WM_TIMER_REFRESH => {
                    if msg.wparam() == REFRESH_TIMER_ID {
                        self.maybe_refresh_hotkey();
                        self.state.refresh();
                    }
                }
                _ => {}
            }
        }
        log::info!(
            "Message loop exited; cleaning up {} tracked window(s)",
            self.state.len()
        );
    }

    fn handle_hotkey(&mut self, id: i32) {
        match id {
            HK_TOGGLE => {
                let Some(hwnd) = window::current_foreground() else {
                    log::warn!("No suitable foreground window to toggle");
                    return;
                };
                let now_pinned = self.state.toggle(hwnd);
                log::info!(
                    "Toggle → {} (HWND {})",
                    if now_pinned { "PINNED" } else { "unpinned" },
                    fmt_hwnd(hwnd)
                );
            }
            HK_QUIT => {
                log::info!("Quit hotkey received");
                self.state.clear();
                win32::post_quit();
            }
            other => log::debug!("Unknown hotkey id: {other}"),
        }
    }
}

impl Drop for Controller {
    fn drop(&mut self) {
        if self.timer_installed {
            win32::uninstall_thread_timer(REFRESH_TIMER_ID);
        }
    }
}
