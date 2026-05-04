//! Border drawing for overlay windows.
//!
//! On every WM_PAINT we:
//!   1. fill the **entire client area** (via `GetClientRect`, NOT `rcPaint`)
//!      with the magenta color key, which the layered window translates to
//!      fully-transparent pixels;
//!   2. draw a colored border on top.
//!
//! Color and thickness come from the live `SharedConfig` so user changes in
//! the Options panel show up on the next paint without restarting.

use crate::platform::win32::{self, Hwnd};
use crate::runtime;

/// Fallback values used when (1) `runtime::config()` has not been installed
/// yet (i.e. extremely early in startup), or (2) the runtime config crate
/// is being exercised in isolation.
const FALLBACK_COLOR_RGB: u32 = 0xFF_A5_00; // strong orange
const FALLBACK_THICKNESS: i32 = 3;

/// Convert RGB (`0xRRGGBB`, the format users see in color pickers) to BGR
/// (`0x00BBGGRR`, the format GDI's `CreateSolidBrush` expects).
fn rgb_to_bgr(rgb: u32) -> u32 {
    let r = (rgb >> 16) & 0xFF;
    let g = (rgb >> 8) & 0xFF;
    let b = rgb & 0xFF;
    (b << 16) | (g << 8) | r
}

/// Called by the platform layer on every WM_PAINT for an overlay window.
pub fn paint(hwnd: Hwnd) {
    let (color_bgr, thickness) = current_style();

    let scope = win32::begin_paint(hwnd);
    let rect = scope.client_rect(); // full client area, see module note.
    // Step 1: make the body fully transparent.
    win32::fill_with_color_key(scope.hdc(), rect);
    // Step 2: draw the visible border on top.
    win32::draw_border(scope.hdc(), rect, color_bgr, thickness);
}

/// Read the current overlay style. We snapshot inside this function so the
/// rwlock guard is dropped before any unsafe Win32 call runs.
fn current_style() -> (u32, i32) {
    if let Some(cfg) = runtime::config() {
        let snap = cfg.snapshot();
        return (rgb_to_bgr(snap.overlay.color_rgb), snap.overlay.thickness);
    }
    (rgb_to_bgr(FALLBACK_COLOR_RGB), FALLBACK_THICKNESS)
}
