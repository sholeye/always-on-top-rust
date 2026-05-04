//! Watch `config.json` for external edits and trigger a `SharedConfig` reload.
//!
//! We debounce by ignoring events that fire while we're inside our own
//! `update_and_persist` write (the version counter doesn't change for a
//! no-op reload, so duplicate notifications are harmless — but we still
//! prefer not to thrash).

use std::path::PathBuf;
use std::sync::mpsc;
use std::time::Duration;

use notify::{recommended_watcher, Event, EventKind, RecursiveMode, Watcher};

use crate::config::SharedConfig;

/// Spawn a background thread that watches the config file's parent
/// directory (file-level watching is unreliable on Windows when editors do
/// atomic writes). Reloads `shared` on relevant events.
///
/// Returns the `Watcher` instance — the caller must keep it alive for the
/// duration of the program.
pub fn spawn(shared: SharedConfig) -> Option<Box<dyn Watcher + Send>> {
    let path = shared.path().to_path_buf();
    let parent = path.parent()?.to_path_buf();
    let target_name = path.file_name()?.to_os_string();

    let (tx, rx) = mpsc::channel::<notify::Result<Event>>();

    let mut watcher = match recommended_watcher(move |res| {
        let _ = tx.send(res);
    }) {
        Ok(w) => w,
        Err(e) => {
            log::warn!("Could not create file watcher: {e}");
            return None;
        }
    };

    if let Err(e) = watcher.watch(&parent, RecursiveMode::NonRecursive) {
        log::warn!("Could not watch {}: {e}", parent.display());
        return None;
    }

    let shared_for_thread = shared.clone();
    std::thread::spawn(move || {
        // Coalesce bursts (text editors often write+rename in quick
        // succession). We block on the channel, then drain anything that
        // arrives within a short window, then reload once.
        for first in rx.iter() {
            if !is_relevant(&first, &target_name) {
                continue;
            }
            // Drain extras.
            let drain_until = std::time::Instant::now() + Duration::from_millis(150);
            while let Ok(extra) = rx.recv_timeout(
                drain_until.saturating_duration_since(std::time::Instant::now()),
            ) {
                let _ = is_relevant(&extra, &target_name); // discarded
            }
            if shared_for_thread.reload_from_disk() {
                log::info!("Config reloaded from disk");
            }
        }
    });

    Some(Box::new(watcher) as Box<dyn Watcher + Send>)
}

fn is_relevant(res: &notify::Result<Event>, target_name: &std::ffi::OsString) -> bool {
    let Ok(event) = res else { return false; };
    if !matches!(
        event.kind,
        EventKind::Modify(_) | EventKind::Create(_) | EventKind::Remove(_)
    ) {
        return false;
    }
    event.paths.iter().any(|p: &PathBuf| {
        p.file_name().map(|n| n == target_name.as_os_str()).unwrap_or(false)
    })
}
