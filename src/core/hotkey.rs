//! Global hotkey registration. The actual `WM_HOTKEY` dispatch happens in the
//! main message loop (see `app::controller`); this module only owns the
//! registration lifecycle so handles cannot leak.

use crate::platform::win32::{self, HotkeyMods, Win32Result};

/// A registered global hotkey. Dropping it unregisters automatically — this
/// is the main reason this thin wrapper exists.
pub struct Hotkey {
    id: i32,
}

impl Hotkey {
    /// Register `mods + vk` as a process-global hotkey identified by `id`.
    pub fn register(id: i32, mods: HotkeyMods, vk: u32) -> Win32Result<Self> {
        win32::register_hotkey(id, mods, vk)?;
        Ok(Self { id })
    }

    pub fn id(&self) -> i32 {
        self.id
    }
}

impl Drop for Hotkey {
    fn drop(&mut self) {
        win32::unregister_hotkey(self.id);
    }
}
