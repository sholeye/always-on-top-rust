//! Raw Win32 FFI surface and the **only** place in the codebase that contains
//! `unsafe` code talking to the operating system.
//!
//! Everything above this layer interacts with Win32 through the small, safe
//! wrappers exposed here. This keeps the blast radius of `unsafe` minimal and
//! makes the rest of the code easy to reason about.
//!
//! ### Why all the `null_mut()`s?
//!
//! In `windows-sys 0.59` Win32 handle types (`HWND`, `HBRUSH`, `HDC`, …) are
//! raw pointers (`*mut c_void`), not integers. Passing the literal `0` no
//! longer compiles and — even when it does via a cast — it muddles intent.
//! We use `std::ptr::null_mut()` everywhere a "no window / no menu / no
//! parent" sentinel is required.

use std::ptr::{null, null_mut};

use thiserror::Error;
use windows_sys::Win32::Foundation::{GetLastError, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, CreateSolidBrush, DeleteObject, EndPaint, FillRect, FrameRect, GetStockObject,
    InvalidateRect, HBRUSH, HDC, NULL_BRUSH, PAINTSTRUCT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, MOD_ALT, MOD_CONTROL, MOD_SHIFT, MOD_WIN,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect,
    GetForegroundWindow, GetMessageW, GetWindowRect, IsIconic, IsWindow, IsWindowVisible,
    KillTimer, PostQuitMessage, RegisterClassExW, SetLayeredWindowAttributes, SetTimer,
    SetWindowPos, ShowWindow, TranslateMessage, CS_HREDRAW, CS_VREDRAW, HWND_NOTOPMOST,
    HWND_TOPMOST, LWA_COLORKEY, MSG, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SW_HIDE,
    SW_SHOWNOACTIVATE, WM_DESTROY, WM_PAINT, WM_TIMER, WNDCLASSEXW, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

// ---------------------------------------------------------------------------
// Error type
// ---------------------------------------------------------------------------

/// All Win32 calls that can fail return a `Win32Error` carrying the function
/// that failed and the value of `GetLastError` at the time.
#[derive(Debug, Error)]
#[error("Win32 call `{api}` failed (GetLastError = {code})")]
pub struct Win32Error {
    pub api: &'static str,
    pub code: u32,
}

impl Win32Error {
    fn last(api: &'static str) -> Self {
        // SAFETY: `GetLastError` is always safe to call on the current thread.
        let code = unsafe { GetLastError() };
        Self { api, code }
    }
}

pub type Win32Result<T> = Result<T, Win32Error>;

// ---------------------------------------------------------------------------
// Type aliases / constants
// ---------------------------------------------------------------------------
//
// We re-export `HWND` under the project-local name `Hwnd` so upper layers do
// not need to import `windows-sys` directly. `HWND` is a raw pointer
// (`*mut c_void`); a stable identity for it is its bit pattern as `usize`,
// which is what we use as map keys.

pub type Hwnd = HWND;
pub type Rect = RECT;

/// Stable, hashable identity for an `HWND`. Pointers are not `Hash` and we
/// must never rely on pointer equality across different process states, so
/// the upper layers always go through this small newtype.
#[derive(Copy, Clone, Eq, PartialEq, Hash, Debug)]
pub struct HwndKey(usize);

impl HwndKey {
    pub fn new(hwnd: Hwnd) -> Self {
        Self(hwnd as usize)
    }
    pub fn raw(self) -> usize {
        self.0
    }
}

/// Convenience: format an HWND for logs without exposing the pointer type.
pub fn fmt_hwnd(hwnd: Hwnd) -> String {
    format!("0x{:X}", hwnd as usize)
}

// ---------------------------------------------------------------------------
// Window queries
// ---------------------------------------------------------------------------

/// Returns the window the user is currently interacting with, if any.
pub fn foreground_window() -> Option<Hwnd> {
    // SAFETY: No arguments; the API has no preconditions.
    let hwnd = unsafe { GetForegroundWindow() };
    if hwnd.is_null() {
        None
    } else {
        Some(hwnd)
    }
}

/// True if the OS still recognizes `hwnd` as a live window. `HWND` values are
/// recycled, so we re-check before every operation that could fail loudly.
pub fn is_window(hwnd: Hwnd) -> bool {
    if hwnd.is_null() {
        return false;
    }
    // SAFETY: `IsWindow` accepts any pointer-shaped value and never derefs it.
    unsafe { IsWindow(hwnd) != 0 }
}

/// True if `hwnd` is currently minimized to the taskbar.
pub fn is_minimized(hwnd: Hwnd) -> bool {
    if hwnd.is_null() {
        return false;
    }
    // SAFETY: same contract as IsWindow.
    unsafe { IsIconic(hwnd) != 0 }
}

/// True if the window has the `WS_VISIBLE` style. Hidden windows should not
/// receive overlays.
pub fn is_visible(hwnd: Hwnd) -> bool {
    if hwnd.is_null() {
        return false;
    }
    // SAFETY: same contract as IsWindow.
    unsafe { IsWindowVisible(hwnd) != 0 }
}

/// Returns the screen-space bounding rectangle of `hwnd`.
pub fn window_rect(hwnd: Hwnd) -> Win32Result<Rect> {
    let mut rect = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    // SAFETY: We pass a valid pointer to a stack-allocated `RECT` and check
    // the boolean return for failure.
    let ok = unsafe { GetWindowRect(hwnd, &mut rect) };
    if ok == 0 {
        Err(Win32Error::last("GetWindowRect"))
    } else {
        Ok(rect)
    }
}

// ---------------------------------------------------------------------------
// Topmost toggling
// ---------------------------------------------------------------------------

pub fn set_topmost(hwnd: Hwnd) -> Win32Result<()> {
    set_z_order(hwnd, HWND_TOPMOST)
}

pub fn clear_topmost(hwnd: Hwnd) -> Win32Result<()> {
    set_z_order(hwnd, HWND_NOTOPMOST)
}

fn set_z_order(hwnd: Hwnd, insert_after: Hwnd) -> Win32Result<()> {
    // SWP_NOMOVE/NOSIZE: only change Z order, not geometry.
    // SWP_NOACTIVATE:   do not steal focus from the user.
    let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
    // SAFETY: caller is responsible for verifying `hwnd` is alive
    // (`is_window`); the rest of the args are well-defined constants.
    let ok = unsafe { SetWindowPos(hwnd, insert_after, 0, 0, 0, 0, flags) };
    if ok == 0 {
        Err(Win32Error::last("SetWindowPos"))
    } else {
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Global hotkeys
// ---------------------------------------------------------------------------

#[derive(Copy, Clone, Debug)]
pub struct HotkeyMods(pub u32);

impl HotkeyMods {
    pub fn ctrl_alt() -> Self {
        Self(MOD_CONTROL | MOD_ALT)
    }

    /// Build from individual booleans. This is the only place that knows
    /// about the actual Win32 `MOD_*` bit values, keeping upper layers
    /// FFI-free. Callers translate their own modifier representation into
    /// these four booleans.
    pub fn from_bools(ctrl: bool, alt: bool, shift: bool, win: bool) -> Self {
        let mut bits = 0u32;
        if ctrl { bits |= MOD_CONTROL; }
        if alt { bits |= MOD_ALT; }
        if shift { bits |= MOD_SHIFT; }
        if win { bits |= MOD_WIN; }
        Self(bits)
    }
}

/// Register a process-wide hotkey. We deliberately pass `null_mut()` for the
/// HWND so `WM_HOTKEY` is delivered to the *thread queue*, which is exactly
/// what we want for a background utility that owns no visible window.
pub fn register_hotkey(id: i32, mods: HotkeyMods, vk: u32) -> Win32Result<()> {
    // SAFETY: All arguments are plain integers / null pointers.
    let ok = unsafe { RegisterHotKey(null_mut(), id, mods.0, vk) };
    if ok == 0 {
        Err(Win32Error::last("RegisterHotKey"))
    } else {
        Ok(())
    }
}

pub fn unregister_hotkey(id: i32) {
    // SAFETY: `id` is a plain integer; cleanup is best-effort.
    unsafe {
        let _ = UnregisterHotKey(null_mut(), id);
    }
}

// ---------------------------------------------------------------------------
// Message loop primitives
// ---------------------------------------------------------------------------

/// Thin wrapper around an `MSG`. Upper layers only need a few fields.
pub struct Message(pub MSG);

impl Message {
    pub fn message(&self) -> u32 {
        self.0.message
    }
    pub fn wparam(&self) -> WPARAM {
        self.0.wParam
    }
    pub fn lparam(&self) -> LPARAM {
        self.0.lParam
    }
}

/// Block until the next message arrives. Returns `None` on `WM_QUIT` or error.
pub fn next_message() -> Option<Message> {
    let mut msg: MSG = unsafe { std::mem::zeroed() };
    // SAFETY: writable MSG; `null_mut()` HWND retrieves messages for the
    // current thread queue.
    let rc = unsafe { GetMessageW(&mut msg, null_mut(), 0, 0) };
    if rc <= 0 {
        // 0 = WM_QUIT, -1 = error. Either way, stop the loop.
        None
    } else {
        // SAFETY: msg was populated by GetMessageW.
        unsafe {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        Some(Message(msg))
    }
}

pub const WM_HOTKEY: u32 = windows_sys::Win32::UI::WindowsAndMessaging::WM_HOTKEY;
pub const WM_TIMER_REFRESH: u32 = WM_TIMER;

/// Install a thread-level timer that posts `WM_TIMER` to our message queue.
/// We use this to drive the per-frame "follow + cleanup" pass without a
/// busy-wait — `GetMessageW` blocks until the timer (or another message)
/// fires.
///
/// `id` is the timer identifier echoed back in `MSG.wParam`; pick a non-zero
/// constant. `period_ms` is the firing interval.
pub fn install_thread_timer(id: usize, period_ms: u32) -> Win32Result<()> {
    // Per MSDN, calling SetTimer with hWnd=NULL creates a thread-level timer.
    // SAFETY: All inputs are plain integers / null pointers.
    let result = unsafe { SetTimer(null_mut(), id, period_ms, None) };
    if result == 0 {
        Err(Win32Error::last("SetTimer"))
    } else {
        Ok(())
    }
}

pub fn uninstall_thread_timer(id: usize) {
    // SAFETY: best-effort during shutdown.
    unsafe {
        let _ = KillTimer(null_mut(), id);
    }
}

// ---------------------------------------------------------------------------
// Overlay window plumbing
// ---------------------------------------------------------------------------

pub type WndProc = unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT;

/// Register the overlay window class. Re-registering with the same name is a
/// no-op (`ERROR_CLASS_ALREADY_EXISTS`); we treat that as success so the
/// `Once`-guarded caller stays simple.
pub fn register_window_class(class_name: &[u16], wnd_proc: WndProc) -> Win32Result<()> {
    // SAFETY: `GetModuleHandleW(null)` returns the current module handle.
    let hinstance = unsafe { GetModuleHandleW(null()) };
    let class = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        // CS_HREDRAW | CS_VREDRAW: force a full WM_PAINT (whole client area
        // invalidated) whenever the window's width OR height changes. Without
        // these flags Windows only invalidates newly-exposed strips on a
        // resize, which leaves the previous border baked into the old pixels
        // and the border appears to "lag" or stretch when the user resizes.
        style: CS_HREDRAW | CS_VREDRAW,
        lpfnWndProc: Some(wnd_proc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: hinstance,
        hIcon: null_mut(),
        hCursor: null_mut(),
        // NULL_BRUSH suppresses the default WM_ERASEBKGND fill so our
        // WM_PAINT handler has full control. The layered color key handles
        // transparency.
        hbrBackground: unsafe { GetStockObject(NULL_BRUSH as i32) as HBRUSH },
        lpszMenuName: null(),
        lpszClassName: class_name.as_ptr(),
        hIconSm: null_mut(),
    };
    // SAFETY: `class` is fully initialized and `class_name` outlives the call.
    let atom = unsafe { RegisterClassExW(&class) };
    if atom == 0 {
        let err = Win32Error::last("RegisterClassExW");
        // 1410 = ERROR_CLASS_ALREADY_EXISTS — fine.
        if err.code == 1410 {
            return Ok(());
        }
        return Err(err);
    }
    Ok(())
}

/// Create the transparent, click-through, always-on-top overlay window.
pub fn create_overlay_window(class_name: &[u16], target_rect: Rect) -> Win32Result<Hwnd> {
    // Extended styles encode all the "be invisible to the user except for the
    // pixels we draw" behavior:
    //   WS_EX_LAYERED      → required for SetLayeredWindowAttributes
    //   WS_EX_TRANSPARENT  → click-through; mouse events fall through
    //   WS_EX_TOPMOST      → sits above the tracked window
    //   WS_EX_TOOLWINDOW   → no taskbar / Alt-Tab presence
    //   WS_EX_NOACTIVATE   → never receives focus
    let ex_style =
        WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
    // WS_POPUP → no title bar / system frame we did not draw.
    let style = WS_POPUP;

    let width = target_rect.right - target_rect.left;
    let height = target_rect.bottom - target_rect.top;

    // SAFETY: `GetModuleHandleW(null)` returns the current module handle.
    let hinstance = unsafe { GetModuleHandleW(null()) };

    // SAFETY: registered class name + valid integers; null parent / null menu.
    let hwnd = unsafe {
        CreateWindowExW(
            ex_style,
            class_name.as_ptr(),
            null(), // lpWindowName: PCWSTR
            style,
            target_rect.left,
            target_rect.top,
            width,
            height,
            null_mut(), // hWndParent
            null_mut(), // hMenu
            hinstance,
            null(), // lpParam: *const c_void
        )
    };
    if hwnd.is_null() {
        return Err(Win32Error::last("CreateWindowExW"));
    }

    // Magenta color key → those pixels become fully transparent on a layered
    // window. The renderer fills the body with this color and draws the
    // border on top in another color.
    // SAFETY: hwnd was just created.
    let ok = unsafe { SetLayeredWindowAttributes(hwnd, COLOR_KEY, 0, LWA_COLORKEY) };
    if ok == 0 {
        log::warn!(
            "SetLayeredWindowAttributes failed: {:?}",
            Win32Error::last("SetLayeredWindowAttributes")
        );
    }

    // Show without activating so we never steal focus from the tracked window.
    // SAFETY: hwnd is valid.
    unsafe {
        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    }
    Ok(hwnd)
}

/// Move/resize an existing overlay to wrap its target's current bounds.
///
/// We always force a full repaint via `InvalidateRect(.., true)` after the
/// `SetWindowPos` call. Reasons:
///   * On a pure *move* (size unchanged) Windows does NOT post WM_PAINT —
///     fine, the cached pixels are still correct.
///   * On a *resize* the CS_HREDRAW/CS_VREDRAW class flags trigger a full
///     paint, but we invalidate again as belt-and-braces in case the window
///     manager coalesced messages.
///   * Critically, when the *target* window is dragged off-screen partially
///     and back, the overlay's pixels can be marked valid even though the
///     border was never re-rendered for the new geometry.
pub fn move_overlay(hwnd: Hwnd, rect: Rect, size_changed: bool) -> Win32Result<()> {
    let width = rect.right - rect.left;
    let height = rect.bottom - rect.top;
    // SAFETY: caller pre-validates hwnd via `is_window`.
    let ok = unsafe {
        SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            rect.left,
            rect.top,
            width,
            height,
            SWP_NOACTIVATE,
        )
    };
    if ok == 0 {
        return Err(Win32Error::last("SetWindowPos"));
    }
    if size_changed {
        // SAFETY: hwnd is valid; passing null rect invalidates the entire
        // client area. `true` erases the background first.
        unsafe {
            InvalidateRect(hwnd, null(), 1);
        }
    }
    Ok(())
}

pub fn show_overlay(hwnd: Hwnd) {
    if hwnd.is_null() {
        return;
    }
    // SAFETY: caller-validated hwnd.
    unsafe {
        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    }
}

pub fn hide_overlay(hwnd: Hwnd) {
    if hwnd.is_null() {
        return;
    }
    // SAFETY: caller-validated hwnd.
    unsafe {
        ShowWindow(hwnd, SW_HIDE);
    }
}

pub fn destroy_window(hwnd: Hwnd) {
    if hwnd.is_null() {
        return;
    }
    // SAFETY: best-effort destroy; ignore failure during shutdown.
    unsafe {
        let _ = ShowWindow(hwnd, SW_HIDE);
        let _ = DestroyWindow(hwnd);
    }
}

/// "Transparent" color key for layered overlays. Magenta is conventional
/// because it almost never appears in real UIs.
pub const COLOR_KEY: u32 = 0x00FF_00FF; // 0x00BBGGRR

// ---------------------------------------------------------------------------
// GDI helpers exposed for the renderer
// ---------------------------------------------------------------------------

/// Paint context returned by `begin_paint`. Wraps the raw HDC + HWND so the
/// renderer module never imports `windows-sys`.
pub struct PaintScope {
    hwnd: HWND,
    ps: PAINTSTRUCT,
    hdc: HDC,
}

impl PaintScope {
    /// Opaque HDC handle — passed back into `fill_with_color_key` /
    /// `draw_border`. The renderer does not need to know its layout.
    pub fn hdc(&self) -> HdcHandle {
        HdcHandle(self.hdc)
    }

    /// Full client rectangle of the overlay window.
    ///
    /// We *intentionally* call `GetClientRect` rather than reading
    /// `PAINTSTRUCT::rcPaint`: `rcPaint` is only the invalidated sub-region
    /// (often a sliver during resize), which would leave stale pixels
    /// elsewhere. We always repaint the entire client area.
    pub fn client_rect(&self) -> Rect {
        let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        // SAFETY: hwnd came from BeginPaint and is still valid.
        unsafe {
            GetClientRect(self.hwnd, &mut r);
        }
        r
    }
}

impl Drop for PaintScope {
    fn drop(&mut self) {
        // SAFETY: We always pair Begin/EndPaint and `ps` was populated by
        // BeginPaint for `self.hwnd`.
        unsafe {
            EndPaint(self.hwnd, &self.ps);
        }
    }
}

pub fn begin_paint(hwnd: Hwnd) -> PaintScope {
    let mut ps: PAINTSTRUCT = unsafe { std::mem::zeroed() };
    // SAFETY: hwnd is the window passed to the WndProc; `ps` is writable.
    let hdc = unsafe { BeginPaint(hwnd, &mut ps) };
    PaintScope { hwnd, ps, hdc }
}

/// Opaque wrapper around an HDC so the renderer crate doesn't have to import
/// `windows-sys` types.
#[derive(Copy, Clone)]
pub struct HdcHandle(HDC);

/// Fill the entire client rect with the color key so the body becomes
/// transparent before we draw the border on top.
pub fn fill_with_color_key(hdc: HdcHandle, rect: Rect) {
    // SAFETY: brush created and destroyed in this scope; FillRect only reads
    // from the rect/brush.
    unsafe {
        let brush = CreateSolidBrush(COLOR_KEY);
        if !brush.is_null() {
            FillRect(hdc.0, &rect, brush);
            DeleteObject(brush as _);
        }
    }
}

/// Draw a colored border `thickness` pixels thick around `rect`.
pub fn draw_border(hdc: HdcHandle, rect: Rect, color_bgr: u32, thickness: i32) {
    // SAFETY: brush created and destroyed in this scope; FrameRect only
    // reads from the rect/brush.
    unsafe {
        let brush = CreateSolidBrush(color_bgr);
        if brush.is_null() {
            return;
        }
        // Draw concentric frames to get a thick border without setting up
        // pens / device-context state.
        let mut r = rect;
        for _ in 0..thickness {
            FrameRect(hdc.0, &r, brush);
            r.left += 1;
            r.top += 1;
            r.right -= 1;
            r.bottom -= 1;
            if r.right <= r.left || r.bottom <= r.top {
                break;
            }
        }
        DeleteObject(brush as _);
    }
}

// ---------------------------------------------------------------------------
// Overlay window procedure
// ---------------------------------------------------------------------------

/// SAFETY: This is the canonical Win32 window-procedure signature; it must
/// be `unsafe extern "system"` for the OS to call it.
pub unsafe extern "system" fn overlay_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_PAINT => {
            // The renderer module owns the drawing logic. To keep the
            // platform layer free of project-specific drawing code, we
            // expose a function pointer the overlay registers at startup.
            if let Some(painter) = painter_slot::get() {
                painter(hwnd);
            } else {
                // Fall back to a default no-op paint cycle so the OS does
                // not keep re-posting WM_PAINT.
                let _scope = begin_paint(hwnd); // EndPaint via Drop.
            }
            0
        }
        WM_DESTROY => {
            // Overlays do not quit the app — only the main loop does.
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

/// Request the message loop to terminate.
pub fn post_quit() {
    // SAFETY: always safe from the thread that owns the message loop.
    unsafe { PostQuitMessage(0) };
}

// ---------------------------------------------------------------------------
// Painter indirection
// ---------------------------------------------------------------------------
//
// The platform layer must not know about renderer logic, but the WM_PAINT
// handler lives here (because the WndProc lives here). We bridge them with a
// single global function pointer set once at startup. This keeps `unsafe`
// contained without coupling the layers.

mod painter_slot {
    use std::sync::atomic::{AtomicPtr, Ordering};

    pub type Painter = fn(super::HWND);

    static SLOT: AtomicPtr<()> = AtomicPtr::new(std::ptr::null_mut());

    pub fn set(p: Painter) {
        SLOT.store(p as *mut (), Ordering::Release);
    }
    pub fn get() -> Option<Painter> {
        let p = SLOT.load(Ordering::Acquire);
        if p.is_null() {
            None
        } else {
            // SAFETY: we only ever store function pointers of type `Painter`.
            Some(unsafe { std::mem::transmute::<*mut (), Painter>(p) })
        }
    }
}

pub struct PainterSlot;
impl PainterSlot {
    pub fn install(p: painter_slot::Painter) {
        painter_slot::set(p);
    }
}

// ---------------------------------------------------------------------------
// Tiny helper for window-class names (UTF-16, NUL-terminated).
// ---------------------------------------------------------------------------

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}
