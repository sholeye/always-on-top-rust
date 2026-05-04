//! Per-window transparent border overlay.
//!
//! Each pinned window gets one `Overlay`. The overlay is a layered, click-
//! through, no-activate top-most window. We register the window class once
//! (lazily) for the whole process.
//!
//! ### Following the target
//!
//! `follow()` is called on every refresh tick (~30 ms). To keep the work
//! per-tick minimal we cache the last rect we pushed to Win32 and:
//!   * skip the call entirely if nothing changed,
//!   * tell the platform layer whether the *size* changed so it can decide
//!     whether to invalidate the client area for a full repaint.
//!
//! Without this, a resize would only repaint newly-exposed strips and the
//! border would appear stale or "lag" behind the target window.

use std::sync::Once;

use crate::overlay::renderer;
use crate::platform::win32::{self, Hwnd, Rect, Win32Result};

const CLASS_NAME: &str = "StickyOverlayClass";

static REGISTER: Once = Once::new();

fn ensure_class_registered() {
    REGISTER.call_once(|| {
        // Wire the WM_PAINT handler in the platform layer to our renderer.
        win32::PainterSlot::install(renderer::paint);
        let class = win32::wide(CLASS_NAME);
        if let Err(e) = win32::register_window_class(&class, win32::overlay_wnd_proc) {
            log::error!("Failed to register overlay class: {e}");
        }
    });
}

fn rects_equal(a: &Rect, b: &Rect) -> bool {
    a.left == b.left && a.top == b.top && a.right == b.right && a.bottom == b.bottom
}

fn size_of(r: &Rect) -> (i32, i32) {
    (r.right - r.left, r.bottom - r.top)
}

/// Owns one overlay window. Dropping destroys it.
pub struct Overlay {
    hwnd: Hwnd,
    /// Last rect pushed to the OS — used to skip no-op SetWindowPos calls
    /// and to detect resize vs pure move.
    last_rect: Rect,
}

impl Overlay {
    pub fn create_for(target: Hwnd) -> Win32Result<Self> {
        ensure_class_registered();
        let rect = win32::window_rect(target)?;
        let class = win32::wide(CLASS_NAME);
        let hwnd = win32::create_overlay_window(&class, rect)?;
        Ok(Self { hwnd, last_rect: rect })
    }

    /// Move the overlay to wrap `target`'s current bounds.
    pub fn follow(&mut self, target: Hwnd) -> Win32Result<()> {
        let rect = win32::window_rect(target)?;
        if rects_equal(&rect, &self.last_rect) {
            return Ok(()); // nothing to do — common case while idle.
        }
        let size_changed = size_of(&rect) != size_of(&self.last_rect);
        win32::move_overlay(self.hwnd, rect, size_changed)?;
        self.last_rect = rect;
        Ok(())
    }
}

impl Drop for Overlay {
    fn drop(&mut self) {
        win32::destroy_window(self.hwnd);
    }
}
