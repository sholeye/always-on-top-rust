# Sticky — Always-On-Top Toggle for Windows

A small, focused Windows desktop utility written in Rust that lets you pin any
window to "always on top" using a global hotkey, with a visible colored border
overlay so you always know which windows are sticky.

> **Default hotkey:** `Ctrl + Alt + T` — toggles topmost on the currently
> focused window.

---

## Features

- **Global hotkey** registered through Win32 (`RegisterHotKey`) — fully
  event-driven, no polling.
- **Toggle topmost** on the foreground window using `SetWindowPos` with
  `HWND_TOPMOST` / `HWND_NOTOPMOST`.
- **Multi-window support** — any number of windows can be sticky at once.
- **Visible border overlay** — a transparent, click-through layered window
  draws a colored frame around each sticky window and follows it as it moves
  or resizes.
- **Automatic cleanup** — when a tracked window is closed or becomes invalid,
  its state and overlay are released.
- **Background utility** — runs without its own visible main window; lives on
  a hidden message-only window driving the Win32 message loop.

---

## How it works (high-level architecture)

```
+-------------------+        WM_HOTKEY        +---------------------+
|  Win32 message    |  ───────────────────▶   |   Controller        |
|  loop (hidden     |                         |   (app/controller)  |
|  window)          |  ◀── WM_TIMER tick ──   |                     |
+-------------------+                         +----------+----------+
                                                         │
                                       toggle / refresh  │
                                                         ▼
                                           +-------------+-------------+
                                           |   StateManager (core)     |
                                           |   HashMap<HWND, ...>      |
                                           +------+-------------+------+
                                                  │             │
                                  set topmost     │             │ create / move /
                                  via Win32       ▼             ▼ destroy overlay
                                           +-----------+   +-----------+
                                           |  window   |   |  overlay  |
                                           |  (core)   |   |  + render |
                                           +-----------+   +-----------+
                                                  \\           /
                                                   ▼          ▼
                                           +---------------------+
                                           |  platform::win32    |
                                           |  (all unsafe FFI)   |
                                           +---------------------+
```

Layers, top to bottom:

| Layer        | Responsibility                                                  |
|--------------|-----------------------------------------------------------------|
| `app`        | Orchestration: wires hotkey events to state changes.            |
| `core`       | Domain logic: window ops, hotkey abstraction, state registry.   |
| `overlay`    | Border-overlay window lifecycle + GDI drawing.                  |
| `platform`   | The **only** module that contains `unsafe` FFI to Win32.        |

The rule: **`unsafe` lives in `platform`**. Everything above that layer talks
to Win32 through small, safe wrappers that return `Result<…, Win32Error>`.

---

## Build & run

Requirements:

- Windows 10 or 11
- Rust (stable) with the MSVC toolchain — install via
  [rustup](https://rustup.rs/), then:

  ```powershell
  rustup default stable-x86_64-pc-windows-msvc
  ```

Build and run:

```powershell
cargo run --release
```

Optional logging:

```powershell
$env:RUST_LOG="info"; cargo run --release
# or "debug" for verbose Win32 traces
```

Once running, focus any window and press **Ctrl + Alt + T**:

- First press → window becomes topmost, a colored border appears around it.
- Second press → topmost is removed, the border disappears.

Press **Ctrl + Alt + Q** to quit cleanly.

---

## Project layout

```
src/
├── app/
│   ├── controller.rs   # Wires hotkey events → state mutations
│   └── mod.rs
├── core/
│   ├── hotkey.rs       # Safe wrapper around RegisterHotKey + WM_HOTKEY
│   ├── state.rs        # HashMap<HWND, WindowState> registry
│   ├── window.rs       # Foreground window + topmost toggling
│   └── mod.rs
├── overlay/
│   ├── overlay.rs      # Per-tracked-window transparent overlay window
│   ├── renderer.rs     # GDI border drawing
│   └── mod.rs
├── platform/
│   ├── win32.rs        # Raw FFI + safe wrappers (the only `unsafe` zone)
│   └── mod.rs
└── main.rs             # Entry point: init logging + run controller
```

---

## Edge cases handled

- **Window closed while tracked** — detected via `IsWindow`; entry and overlay
  are removed on the next refresh tick.
- **Invalid HWND** (e.g. desktop, shell tray) — rejected before being added to
  state.
- **Fullscreen apps** — topmost still applies; the overlay sits above but is
  click-through, so it does not interfere with input.
- **Repeated toggles** — idempotent; state is the single source of truth.
- **Admin vs non-admin** — Windows blocks lower-integrity processes from
  manipulating higher-integrity windows. The error is logged and ignored
  rather than crashing.

---

## License

MIT

---

## Changelog

### 0.2.0 — Bug-fix & refactor pass

- **Correct null-pointer usage** for every Win32 call that takes an `HWND`,
  `HMENU`, `HICON`, `HCURSOR`, `HBRUSH`, or `PCWSTR`. Replaced literal `0`
  arguments with `std::ptr::null_mut()` / `std::ptr::null()` so the code
  matches the pointer-typed handles introduced in `windows-sys` 0.59.
- **Overlay tracking actually works.** Added a thread-level `SetTimer`
  (~30 ms) that posts `WM_TIMER` into the message queue. The controller
  calls `StateManager::refresh` on every tick, which calls `GetWindowRect`
  and `SetWindowPos` for each tracked overlay. No busy-wait —
  `GetMessageW` still blocks between ticks.
- **Auto-cleanup** when a tracked window is **closed** *or* **minimized**:
  the overlay is destroyed, the topmost flag is cleared (when the window
  still exists), and the entry is dropped from the registry. The user can
  re-pin a restored window with the hotkey.
- **`PaintScope::client_rect`** now calls `GetClientRect` instead of reading
  `PAINTSTRUCT::rcPaint`, so the body fill + border cover the whole overlay
  even during partial invalidations (e.g. mid-resize).
- **`HwndKey`** newtype gives the `HashMap` a stable, hashable key without
  storing raw pointers as map keys.
- **Rejected at pin-time:** dead, hidden, and minimized foreground windows.
- **No `unwrap()` on Win32 results** — all failures are routed through
  `Win32Result` and logged, never panicked on.

### 0.3.0 — Options panel

- New **Options window** (egui via `eframe`) with live preview:
  - Hotkey: Ctrl/Alt/Shift/Win checkboxes + a curated key dropdown
    (A–Z, 0–9, F1–F12, arrows, common navigation keys).
  - Overlay border color (RGB color picker) and thickness (1–20 px).
  - **Apply** button persists to disk; **Reset** restores defaults.
- **Live reload** — changes apply on the next overlay paint and the next
  controller timer tick. No restart needed.
- **External edits** to `config.json` are detected via the OS file watcher
  (`notify`) and merged into the live state, with the Options window
  refreshing automatically.
- Config stored at `%APPDATA%\sticky\sticky\config.json` (resolved via the
  `directories` crate; falls back to next-to-exe if `%APPDATA%` is unset).
- Threading: egui owns the **main thread** (Win32 / winit requirement);
  the Win32 controller runs on its **own thread**. They share state via
  `Arc<RwLock<Config>>` plus an `AtomicU64` version counter, so the
  controller can cheaply detect changes on each ~30 ms timer tick and
  re-register the hotkey only when needed.
- Quit hotkey is intentionally fixed at **Ctrl + Alt + Q** so users can
  always exit even after misconfiguring the toggle hotkey.

### Project layout (additions)

```
src/
├── config/
│   ├── mod.rs          # Config data model + SharedConfig + JSON I/O
│   ├── keys.rs         # Curated virtual-key catalog for the dropdown
│   └── watcher.rs      # notify-based file watcher → reload
├── ui/
│   ├── mod.rs
│   └── options_window.rs   # eframe/egui Options window
└── runtime.rs          # Process-wide handles (e.g. SharedConfig for renderer)
```
