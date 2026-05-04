//! Catalog of selectable virtual keys for the hotkey dropdown.
//!
//! We deliberately expose a curated list rather than every Win32 VK_* — most
//! users want a letter, function key, or arrow, and a 200-entry combo box is
//! a bad UX. The catalog is sorted by category then label.

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct VirtualKey {
    pub vk: u32,
    pub label: &'static str,
}

/// Virtual-key codes we don't want to spell out as raw integers everywhere.
mod vk {
    // F1..F12
    pub const F1: u32 = 0x70;
    pub const F12: u32 = 0x7B;
    // Arrows
    pub const LEFT: u32 = 0x25;
    pub const UP: u32 = 0x26;
    pub const RIGHT: u32 = 0x27;
    pub const DOWN: u32 = 0x28;
    // Misc
    pub const SPACE: u32 = 0x20;
    pub const TAB: u32 = 0x09;
    pub const RETURN: u32 = 0x0D;
    pub const ESCAPE: u32 = 0x1B;
    pub const INSERT: u32 = 0x2D;
    pub const DELETE: u32 = 0x2E;
    pub const HOME: u32 = 0x24;
    pub const END: u32 = 0x23;
    pub const PAGE_UP: u32 = 0x21;
    pub const PAGE_DOWN: u32 = 0x22;
}

/// Returns the curated list of selectable keys.
pub fn vk_catalog() -> Vec<VirtualKey> {
    let mut out: Vec<VirtualKey> = Vec::new();

    // Letters A..Z — VK code is just the uppercase ASCII byte.
    for c in b'A'..=b'Z' {
        out.push(VirtualKey { vk: c as u32, label: letter_label(c) });
    }
    // Digits 0..9 (top row).
    for c in b'0'..=b'9' {
        out.push(VirtualKey { vk: c as u32, label: digit_label(c) });
    }
    // F1..F12.
    for (i, vk) in (vk::F1..=vk::F12).enumerate() {
        out.push(VirtualKey { vk, label: F_LABELS[i] });
    }
    out.push(VirtualKey { vk: vk::SPACE, label: "Space" });
    out.push(VirtualKey { vk: vk::TAB, label: "Tab" });
    out.push(VirtualKey { vk: vk::RETURN, label: "Enter" });
    out.push(VirtualKey { vk: vk::ESCAPE, label: "Esc" });
    out.push(VirtualKey { vk: vk::INSERT, label: "Insert" });
    out.push(VirtualKey { vk: vk::DELETE, label: "Delete" });
    out.push(VirtualKey { vk: vk::HOME, label: "Home" });
    out.push(VirtualKey { vk: vk::END, label: "End" });
    out.push(VirtualKey { vk: vk::PAGE_UP, label: "PageUp" });
    out.push(VirtualKey { vk: vk::PAGE_DOWN, label: "PageDown" });
    out.push(VirtualKey { vk: vk::LEFT, label: "←" });
    out.push(VirtualKey { vk: vk::UP, label: "↑" });
    out.push(VirtualKey { vk: vk::RIGHT, label: "→" });
    out.push(VirtualKey { vk: vk::DOWN, label: "↓" });
    out
}

/// Human-readable label for an arbitrary VK code (used to show the current
/// selection in the dropdown header even if the catalog grows later).
pub fn vk_label(vk: u32) -> String {
    if let Some(found) = vk_catalog().into_iter().find(|k| k.vk == vk) {
        return found.label.to_string();
    }
    format!("VK_0x{vk:02X}")
}

// We can't trivially `&'static str` an item built from a `u8`, so use a tiny
// jump table for letters and digits. Cheap and obvious.
fn letter_label(c: u8) -> &'static str {
    const L: [&str; 26] = [
        "A","B","C","D","E","F","G","H","I","J","K","L","M",
        "N","O","P","Q","R","S","T","U","V","W","X","Y","Z",
    ];
    L[(c - b'A') as usize]
}

fn digit_label(c: u8) -> &'static str {
    const D: [&str; 10] = ["0","1","2","3","4","5","6","7","8","9"];
    D[(c - b'0') as usize]
}

const F_LABELS: [&str; 12] = [
    "F1","F2","F3","F4","F5","F6","F7","F8","F9","F10","F11","F12",
];
