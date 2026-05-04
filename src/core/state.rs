//! Central registry of windows the user has pinned.
//!
//! `StateManager` is the single source of truth for "what is currently
//! pinned". Every change to topmost state and every overlay creation /
//! destruction goes through here so the registry can never get out of sync
//! with the OS.

use std::collections::HashMap;

use crate::core::window;
use crate::overlay::overlay::Overlay;
use crate::platform::win32::{fmt_hwnd, Hwnd, HwndKey};

/// One row in the registry.
pub struct WindowState {
    pub hwnd: Hwnd,
    pub is_topmost: bool,
    /// `None` if overlay creation failed at pin time — the window is still
    /// pinned, just without a visible border.
    pub overlay: Option<Overlay>,
}

#[derive(Default)]
pub struct StateManager {
    // We key by `HwndKey` (a usize newtype) instead of the raw HWND pointer
    // because raw pointers are not `Hash` and we want a stable identity.
    windows: HashMap<HwndKey, WindowState>,
}

impl StateManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len(&self) -> usize {
        self.windows.len()
    }

    pub fn contains(&self, hwnd: Hwnd) -> bool {
        self.windows.contains_key(&HwndKey::new(hwnd))
    }

    /// Toggle the pinned state of `hwnd`. Returns `true` if it is now pinned.
    ///
    /// This is the single entry point used by the hotkey handler, so rapid
    /// toggle spam can never desync the registry from reality.
    pub fn toggle(&mut self, hwnd: Hwnd) -> bool {
        if self.contains(hwnd) {
            self.remove(hwnd);
            false
        } else {
            self.add(hwnd)
        }
    }

    /// Returns `true` if the window ended up pinned.
    fn add(&mut self, hwnd: Hwnd) -> bool {
        if !window::is_alive(hwnd) {
            log::warn!("Refusing to track dead HWND {}", fmt_hwnd(hwnd));
            return false;
        }
        if window::is_minimized(hwnd) {
            log::warn!("Refusing to track minimized HWND {}", fmt_hwnd(hwnd));
            return false;
        }
        if let Err(e) = window::pin(hwnd) {
            log::error!("Failed to set topmost: {e}");
            return false;
        }
        let overlay = match Overlay::create_for(hwnd) {
            Ok(o) => Some(o),
            Err(e) => {
                log::warn!("Overlay creation failed: {e} (continuing without border)");
                None
            }
        };
        self.windows.insert(
            HwndKey::new(hwnd),
            WindowState { hwnd, is_topmost: true, overlay },
        );
        log::info!("Pinned HWND {} (total: {})", fmt_hwnd(hwnd), self.windows.len());
        true
    }

    fn remove(&mut self, hwnd: Hwnd) {
        if let Some(state) = self.windows.remove(&HwndKey::new(hwnd)) {
            // Best-effort: if the window is already gone, unpin will fail
            // and that is fine — we only care that the registry is clean.
            if window::is_alive(state.hwnd) {
                if let Err(e) = window::unpin(state.hwnd) {
                    log::warn!("Failed to clear topmost: {e}");
                }
            }
            // Overlay drops here, destroying its window.
            drop(state.overlay);
            log::info!("Unpinned HWND {} (total: {})", fmt_hwnd(hwnd), self.windows.len());
        }
    }

    /// Periodic housekeeping driven by the message-loop timer. Three jobs:
    ///
    /// 1. Drop entries whose target window has been **destroyed** — this
    ///    prevents ghost overlays after the user closes a tracked window.
    /// 2. Drop entries whose target window has been **minimized** — a border
    ///    floating in screen space when the window is iconified is just
    ///    visual noise. The user can re-pin after restoring the window.
    /// 3. Reposition the overlay of every still-live, still-visible entry so
    ///    the border tracks moves and resizes in real time.
    pub fn refresh(&mut self) {
        // Step 1+2: collect keys to drop. We collect first to avoid mutating
        // the map while iterating it.
        let to_drop: Vec<HwndKey> = self
            .windows
            .iter()
            .filter_map(|(k, s)| {
                let dead = !window::is_alive(s.hwnd);
                let iconic = !dead && window::is_minimized(s.hwnd);
                (dead || iconic).then_some((*k, dead, iconic))
            })
            .map(|(k, _, _)| k)
            .collect();

        for key in to_drop {
            if let Some(state) = self.windows.remove(&key) {
                let reason = if !window::is_alive(state.hwnd) { "closed" } else { "minimized" };
                // If the window is still alive (minimized case), clear the
                // topmost flag so it doesn't stay above other windows after
                // the user restores it.
                if window::is_alive(state.hwnd) {
                    let _ = window::unpin(state.hwnd);
                }
                drop(state.overlay);
                log::info!(
                    "Auto-cleanup: dropped {} window {}",
                    reason,
                    fmt_hwnd(state.hwnd)
                );
            }
        }

        // Step 3: reposition surviving overlays. Failures are logged at
        // debug level only — a transient failure (e.g. window briefly in a
        // weird state) should not spam the log.
        for state in self.windows.values_mut() {
            if let Some(overlay) = state.overlay.as_mut() {
                if let Err(e) = overlay.follow(state.hwnd) {
                    log::debug!("Overlay follow failed: {e}");
                }
            }
        }
    }

    /// On shutdown, drop everything cleanly: clear topmost flags and destroy
    /// overlays.
    pub fn clear(&mut self) {
        for (_, state) in self.windows.drain() {
            if window::is_alive(state.hwnd) {
                let _ = window::unpin(state.hwnd);
            }
            drop(state.overlay);
        }
    }
}

impl Drop for StateManager {
    fn drop(&mut self) {
        self.clear();
    }
}
