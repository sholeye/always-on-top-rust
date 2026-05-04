//! User-configurable settings (hotkey + overlay style) with disk persistence
//! and live reload.
//!
//! ## Threading model
//!
//! `SharedConfig` is the single source of truth shared across:
//!
//!   * the **Win32 controller thread** (reads on every timer tick to detect
//!     hotkey changes; reads on every overlay paint for color/thickness),
//!   * the **egui UI thread** (mutates when the user changes a field),
//!   * the **file-watcher thread** (mutates when `config.json` changes
//!     externally).
//!
//! A `RwLock` is sufficient because mutations are user-driven (rare) and
//! reads are short. A monotonically-increasing `version` counter lets the
//! controller cheaply ask "did anything change since last tick?" without
//! diffing the whole struct.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};

use serde::{Deserialize, Serialize};

mod keys;
pub mod watcher;

pub use keys::{vk_catalog, vk_label, VirtualKey};

// ---------------------------------------------------------------------------
// Data model
// ---------------------------------------------------------------------------

/// Hotkey modifier bitmask. Mirrors Win32 `MOD_*` flags but kept as a plain
/// struct so we never leak `windows-sys` types out of the platform layer.
#[derive(Copy, Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Modifiers {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub win: bool,
}

impl Default for Modifiers {
    fn default() -> Self {
        Self { ctrl: true, alt: true, shift: false, win: false }
    }
}

impl Modifiers {
    pub fn label(&self) -> String {
        let mut parts: Vec<&'static str> = Vec::new();
        if self.ctrl { parts.push("Ctrl"); }
        if self.alt { parts.push("Alt"); }
        if self.shift { parts.push("Shift"); }
        if self.win { parts.push("Win"); }
        if parts.is_empty() { "(no modifiers)".into() } else { parts.join("+") }
    }
}

#[derive(Copy, Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct HotkeyConfig {
    pub mods: Modifiers,
    /// Virtual-key code (Win32 VK_*). Stored as `u32` so JSON stays portable
    /// between updates of the `VirtualKey` catalog.
    pub vk: u32,
}

impl Default for HotkeyConfig {
    fn default() -> Self {
        Self {
            mods: Modifiers::default(),
            vk: b'T' as u32,
        }
    }
}

#[derive(Copy, Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct OverlayConfig {
    /// Border color in standard RGB (0xRRGGBB). The platform layer flips
    /// this to BGR for GDI; we keep RGB here because that's what users
    /// expect from a color picker.
    pub color_rgb: u32,
    /// Border thickness in pixels. Clamped to [1, 20] on apply.
    pub thickness: i32,
}

impl Default for OverlayConfig {
    fn default() -> Self {
        Self {
            color_rgb: 0xFF_A5_00, // strong orange
            thickness: 3,
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Config {
    pub hotkey: HotkeyConfig,
    pub overlay: OverlayConfig,
}

impl Config {
    /// Apply sane bounds. Called after every load and every UI-driven edit.
    pub fn sanitize(&mut self) {
        self.overlay.thickness = self.overlay.thickness.clamp(1, 20);
        self.overlay.color_rgb &= 0x00FF_FFFF;
        // Refuse a hotkey with no modifiers AND no key — that would never
        // fire. Force at least Ctrl+Alt as a fallback.
        if self.hotkey.vk == 0 {
            self.hotkey.vk = b'T' as u32;
        }
        if !self.hotkey.mods.ctrl
            && !self.hotkey.mods.alt
            && !self.hotkey.mods.shift
            && !self.hotkey.mods.win
        {
            self.hotkey.mods.ctrl = true;
            self.hotkey.mods.alt = true;
        }
    }
}

// ---------------------------------------------------------------------------
// Shared, version-stamped wrapper
// ---------------------------------------------------------------------------

/// Cheap-to-clone handle to the live config. Cloning bumps the `Arc`
/// refcount; the inner `RwLock<Config>` is shared.
#[derive(Clone)]
pub struct SharedConfig {
    inner: Arc<Inner>,
}

struct Inner {
    config: RwLock<Config>,
    version: AtomicU64,
    path: PathBuf,
}

impl SharedConfig {
    /// Load from disk (or create with defaults if missing) and wrap in the
    /// shared handle.
    pub fn load_or_default(path: PathBuf) -> Self {
        let cfg = read_from_disk(&path).unwrap_or_else(|e| {
            log::warn!("Falling back to default config: {e}");
            Config::default()
        });
        Self {
            inner: Arc::new(Inner {
                config: RwLock::new(cfg),
                version: AtomicU64::new(1),
                path,
            }),
        }
    }

    pub fn snapshot(&self) -> Config {
        self.inner.config.read().expect("config rwlock poisoned").clone()
    }

    /// Read the current version counter. Used by the controller to detect
    /// changes cheaply (no clone, no lock contention beyond an atomic load).
    pub fn version(&self) -> u64 {
        self.inner.version.load(Ordering::Acquire)
    }

    pub fn path(&self) -> &Path {
        &self.inner.path
    }

    /// Replace the config in-place with `next`, sanitize it, bump the
    /// version, and persist to disk. Returns `true` if the new value
    /// actually differs from the previous one.
    pub fn update_and_persist(&self, mut next: Config) -> bool {
        next.sanitize();
        let mut changed = false;
        {
            let mut guard = self.inner.config.write().expect("config rwlock poisoned");
            if *guard != next {
                *guard = next.clone();
                changed = true;
            }
        }
        if changed {
            self.inner.version.fetch_add(1, Ordering::AcqRel);
            if let Err(e) = write_to_disk(&self.inner.path, &next) {
                log::warn!("Could not persist config to {}: {e}", self.inner.path.display());
            }
        }
        changed
    }

    /// Reload from disk (used by the file watcher). Skips the disk write so
    /// we don't bounce notifications back and forth.
    pub fn reload_from_disk(&self) -> bool {
        let next = match read_from_disk(&self.inner.path) {
            Ok(c) => c,
            Err(e) => {
                log::warn!("Reload failed: {e}");
                return false;
            }
        };
        let mut next = next;
        next.sanitize();
        let mut guard = self.inner.config.write().expect("config rwlock poisoned");
        if *guard == next {
            return false;
        }
        *guard = next;
        self.inner.version.fetch_add(1, Ordering::AcqRel);
        true
    }
}

// ---------------------------------------------------------------------------
// Disk I/O
// ---------------------------------------------------------------------------

/// Resolve `%APPDATA%\sticky\config.json` (or platform equivalent).
pub fn default_config_path() -> PathBuf {
    if let Some(dirs) = directories::ProjectDirs::from("dev", "sticky", "sticky") {
        return dirs.config_dir().join("config.json");
    }
    // Fallback: alongside the executable.
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("sticky-config.json")))
        .unwrap_or_else(|| PathBuf::from("sticky-config.json"))
}

fn read_from_disk(path: &Path) -> Result<Config, String> {
    if !path.exists() {
        // First run: create the file with defaults so users can find it.
        let default = Config::default();
        let _ = write_to_disk(path, &default);
        return Ok(default);
    }
    let raw = std::fs::read_to_string(path).map_err(|e| format!("read {}: {e}", path.display()))?;
    let mut cfg: Config = serde_json::from_str(&raw)
        .map_err(|e| format!("parse {}: {e}", path.display()))?;
    cfg.sanitize();
    Ok(cfg)
}

fn write_to_disk(path: &Path, cfg: &Config) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("create {}: {e}", parent.display()))?;
    }
    let json = serde_json::to_string_pretty(cfg).map_err(|e| e.to_string())?;
    std::fs::write(path, json).map_err(|e| format!("write {}: {e}", path.display()))
}
