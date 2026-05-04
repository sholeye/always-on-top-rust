//! Safe abstractions over single-window operations.
//!
//! This module is intentionally tiny: it forwards to `platform::win32` and
//! adds validation (e.g. "is the HWND still alive?") so the rest of the app
//! never has to think about that.

use crate::platform::win32::{self, Hwnd, Rect, Win32Result};

/// Returns the currently focused top-level window, if any. We additionally
/// reject minimized / hidden windows here because pinning one of those would
/// produce a useless overlay floating off-screen.
pub fn current_foreground() -> Option<Hwnd> {
    let hwnd = win32::foreground_window()?;
    if !win32::is_window(hwnd) || win32::is_minimized(hwnd) || !win32::is_visible(hwnd) {
        return None;
    }
    Some(hwnd)
}

/// True only if the OS still recognizes `hwnd` as a live window.
pub fn is_alive(hwnd: Hwnd) -> bool {
    win32::is_window(hwnd)
}

/// True if the window is minimized (iconic). We treat minimization as a
/// "stop tracking" signal — see `StateManager::refresh`.
pub fn is_minimized(hwnd: Hwnd) -> bool {
    win32::is_minimized(hwnd)
}

pub fn rect(hwnd: Hwnd) -> Win32Result<Rect> {
    win32::window_rect(hwnd)
}

/// Make `hwnd` always-on-top.
pub fn pin(hwnd: Hwnd) -> Win32Result<()> {
    win32::set_topmost(hwnd)
}

/// Remove always-on-top from `hwnd`.
pub fn unpin(hwnd: Hwnd) -> Win32Result<()> {
    win32::clear_topmost(hwnd)
}
