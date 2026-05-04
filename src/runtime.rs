//! Process-wide runtime handles.
//!
//! A few subsystems (notably the WM_PAINT handler in the platform layer)
//! cannot easily receive `SharedConfig` through their function signatures
//! because their signatures are dictated by Win32. We expose a single
//! `OnceLock` that those subsystems can read from. Set once at startup.

use std::sync::OnceLock;

use crate::config::SharedConfig;

static CONFIG: OnceLock<SharedConfig> = OnceLock::new();

pub fn install_config(c: SharedConfig) {
    let _ = CONFIG.set(c);
}

pub fn config() -> Option<&'static SharedConfig> {
    CONFIG.get()
}
