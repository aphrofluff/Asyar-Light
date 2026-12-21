//! Thin wrappers over the Win32 APIs Asyar Light needs: window styling,
//! monitor geometry, clipboard, launching, login items, theme and the
//! single-instance handshake.

use std::ffi::c_void;

use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, GlobalFree, COLORREF, ERROR_ALREADY_EXISTS, HANDLE, HWND, LPARAM,
    LRESULT, POINT, WPARAM,
};
use windows::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMWA_BORDER_COLOR, DWMWA_CLOAK, DWMWA_TRANSITIONS_FORCEDISABLED,
    DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::System::Ole::CF_UNICODETEXT;
use windows::Win32::System::Registry::{
    RegCloseKey, RegDeleteValueW, RegGetValueW, RegOpenKeyExW, RegSetValueExW, HKEY,
    HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_SZ, RRF_RT_REG_DWORD, RRF_RT_REG_SZ,
};
use windows::Win32::System::Threading::{
    CreateEventW, CreateMutexW, OpenEventW, SetEvent, WaitForSingleObject, EVENT_MODIFY_STATE,
    INFINITE,
};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Shell::{
    DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass, ShellExecuteW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, GetCursorPos, GetWindowLongPtrW, RemovePropW, SetForegroundWindow,
    SetPropW, SetWindowLongPtrW, SetWindowPos, ASFW_ANY, GWL_EXSTYLE, GWL_STYLE, STYLESTRUCT,
    SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SW_SHOWNORMAL,
    WM_NCACTIVATE, WM_NCDESTROY, WM_PAINT, WM_STYLECHANGING, WS_CAPTION, WS_EX_APPWINDOW,
    WS_EX_TOOLWINDOW, WS_EX_WINDOWEDGE, WS_MAXIMIZEBOX, WS_MINIMIZEBOX, WS_POPUP, WS_SYSMENU,
    WS_THICKFRAME,
};

const RUN_KEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");

/// Extracts the Win32 window handle from a winit window.
pub fn hwnd_of(window: &slint::winit_030::winit::window::Window) -> Option<HWND> {
    use slint::winit_030::winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match window.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(h) => Some(HWND(h.hwnd.get() as *mut c_void)),
        _ => None,
    }
}

/// Rounded corners (Windows 11) and a hairline border in the theme's own
/// colour, `border` as red, green, blue. Without the explicit colour Windows
/// paints the border in the user's accent colour.
pub fn style_window(hwnd: HWND, dark: bool, border: (u8, u8, u8)) {
    let disable_transitions: i32 = 1;
    let corner = DWMWCP_ROUND;
    let dark_flag: i32 = i32::from(dark);
    let border = colorref(border);
    // SAFETY: each attribute takes a pointer to a value of the given size.
    // Failures (older Windows) only lose the cosmetic effect.
    unsafe {
        // Apply before changing the frame or revealing the popup. DWM's
        // default show/activation transition can expose a light strip above
        // the software-rendered content. A launcher should appear instantly.
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_TRANSITIONS_FORCEDISABLED,
            &disable_transitions as *const _ as *const c_void,
            std::mem::size_of_val(&disable_transitions) as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &corner as *const _ as *const c_void,
            std::mem::size_of_val(&corner) as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &dark_flag as *const _ as *const c_void,
            std::mem::size_of_val(&dark_flag) as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR,
            &border as *const _ as *const c_void,
            std::mem::size_of_val(&border) as u32,
        );
    }
}

/// A `COLORREF` is laid out as `0x00BBGGRR`.
fn colorref((r, g, b): (u8, u8, u8)) -> COLORREF {
    COLORREF(u32::from(r) | u32::from(g) << 8 | u32::from(b) << 16)
}

/// The window style of a launcher: a bare popup. The windowing library asks
/// for an ordinary captioned, resizable window and hides the frame itself;
/// to everything else on the desktop that still looks like an app window,
/// so tiling window managers (komorebi, GlazeWM and friends) tile it into
/// their layout and Win+Up maximizes it. A popup is left where it is put.
pub fn launcher_style(style: u32) -> u32 {
    let frame = WS_CAPTION.0 | WS_THICKFRAME.0 | WS_SYSMENU.0 | WS_MINIMIZEBOX.0 | WS_MAXIMIZEBOX.0;
    (style & !frame) | WS_POPUP.0
}

/// The extended style to go with [`launcher_style`]: a tool window, which
/// stays out of Alt+Tab and the taskbar, without the classic raised edge.
pub fn launcher_ex_style(ex_style: u32) -> u32 {
    (ex_style & !(WS_EX_APPWINDOW.0 | WS_EX_WINDOWEDGE.0)) | WS_EX_TOOLWINDOW.0
}

const LAUNCHER_SUBCLASS_ID: usize = 1;

/// Marks a window that [`cloak_until_painted`] hid, until its next paint.
const REVEAL_ON_PAINT: PCWSTR = w!("AsyarLight.RevealOnPaint");

fn set_cloaked(hwnd: HWND, cloaked: bool) {
    let flag: i32 = i32::from(cloaked);
    // SAFETY: DWMWA_CLOAK takes a pointer to a BOOL-sized value. A failure
    // (Windows 7) leaves the window uncloaked, as it was.
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_CLOAK,
            &flag as *const _ as *const c_void,
            std::mem::size_of_val(&flag) as u32,
        );
    }
}

/// Keeps the next show of `hwnd` off the screen until it has been painted.
///
/// Windows puts a shown window, border and all, on screen at once, but its
/// contents only arrive with the `WM_PAINT` that follows some time later:
/// the hairline border would appear around an empty window and the launcher
/// fill in after it. A cloaked window is still shown as far as Windows and
/// the windowing library are concerned, so it is painted as usual; the
/// launcher subclass ([`keep_as_launcher_popup`]) uncloaks it as soon as
/// that first paint is done. Call while the window is hidden, after
/// [`keep_as_launcher_popup`], and follow with [`reveal`] after a short
/// wait in case no paint comes.
pub fn cloak_until_painted(hwnd: HWND) {
    // SAFETY: plain Win32 calls on a window this thread owns.
    unsafe {
        // Any non-null value marks the window; its own handle is one.
        if SetPropW(hwnd, REVEAL_ON_PAINT, Some(HANDLE(hwnd.0))).is_ok() {
            set_cloaked(hwnd, true);
        }
    }
}

/// Uncloaks a window that [`cloak_until_painted`] hid and that has not been
/// painted yet. Does nothing otherwise.
pub fn reveal(hwnd: HWND) {
    // SAFETY: plain Win32 call on a window this thread owns.
    if unsafe { RemovePropW(hwnd, REVEAL_ON_PAINT) }.is_ok_and(|data| !data.is_invalid()) {
        set_cloaked(hwnd, false);
    }
}

/// Makes [`launcher_style`] and [`launcher_ex_style`] stick. The windowing
/// library rewrites the window's styles whenever it shows or hides it, so
/// they are corrected as each change is made rather than patched afterwards,
/// when a window manager may already have acted on the wrong ones. Call
/// while the window is hidden; safe to call repeatedly.
pub fn keep_as_launcher_popup(hwnd: HWND) {
    // SAFETY: called on the thread that owns `hwnd`; the subclass procedure
    // is a plain function and removes itself when the window is destroyed.
    unsafe {
        if !SetWindowSubclass(hwnd, Some(launcher_subclass), LAUNCHER_SUBCLASS_ID, 0).as_bool() {
            return;
        }
        let style = GetWindowLongPtrW(hwnd, GWL_STYLE);
        let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        if launcher_style(style as u32) == style as u32
            && launcher_ex_style(ex_style as u32) == ex_style as u32
        {
            return;
        }
        // Setting the styles back to themselves routes them through
        // `launcher_subclass`, which applies the correction.
        SetWindowLongPtrW(hwnd, GWL_STYLE, style);
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex_style);
        let _ = SetWindowPos(
            hwnd,
            None,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        );
    }
}

unsafe extern "system" fn launcher_subclass(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    // SAFETY: for WM_STYLECHANGING, `lparam` points to a STYLESTRUCT that the
    // receiver may edit. The remaining calls forward to the next handler.
    unsafe {
        if message == WM_NCACTIVATE {
            // The popup has no frame, yet the default handling of activation
            // still paints a classic "Asyar Light" title bar over the top of
            // the window, which stays on screen until the next frame is
            // drawn: a flash on every show. -1 tells DefWindowProc to leave
            // the non-client area alone; activation itself is unaffected.
            return DefSubclassProc(hwnd, message, wparam, LPARAM(-1));
        }
        if message == WM_STYLECHANGING {
            if let Some(change) = (lparam.0 as *mut STYLESTRUCT).as_mut() {
                if wparam.0 as i32 == GWL_STYLE.0 {
                    change.styleNew = launcher_style(change.styleNew);
                } else if wparam.0 as i32 == GWL_EXSTYLE.0 {
                    change.styleNew = launcher_ex_style(change.styleNew);
                }
            }
        } else if message == WM_PAINT {
            // The windowing library draws the frame while it handles the
            // paint, so once it returns the contents are in place.
            let result = DefSubclassProc(hwnd, message, wparam, lparam);
            reveal(hwnd);
            return result;
        } else if message == WM_NCDESTROY {
            let _ = RemovePropW(hwnd, REVEAL_ON_PAINT);
            let _ = RemoveWindowSubclass(hwnd, Some(launcher_subclass), LAUNCHER_SUBCLASS_ID);
        }
        DefSubclassProc(hwnd, message, wparam, lparam)
    }
}

/// Whether Windows ships the font in `file` (a name inside its Fonts folder).
/// Used to prefer the Windows 11 typefaces and fall back to the ones every
/// supported version has.
pub fn has_system_font(file: &str) -> bool {
    std::env::var_os("SystemRoot")
        .map(std::path::PathBuf::from)
        .is_some_and(|root| root.join("Fonts").join(file).exists())
}

pub fn bring_to_front(hwnd: HWND) {
    // SAFETY: plain Win32 call on a window this process owns.
    unsafe {
        let _ = SetForegroundWindow(hwnd);
    }
}

/// Physical work area of the monitor under the mouse pointer, and its scale factor.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WorkArea {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub scale: f32,
}

pub fn work_area_under_cursor() -> Option<WorkArea> {
    // SAFETY: out-pointers reference live stack values.
    unsafe {
        let mut pt = POINT::default();
        GetCursorPos(&mut pt).ok()?;
        let monitor = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(monitor, &mut info).as_bool() {
            return None;
        }
        let (mut dpi_x, mut dpi_y) = (96u32, 96u32);
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y);
        let r = info.rcWork;
        Some(WorkArea {
            x: r.left,
            y: r.top,
            width: r.right - r.left,
            height: r.bottom - r.top,
            scale: dpi_x as f32 / 96.0,
        })
    }
}

/// Places the launcher horizontally centred, a fifth of the way down.
pub fn launcher_origin(area: WorkArea, logical_width: f32) -> (i32, i32) {
    let width = (logical_width * area.scale).round() as i32;
    let x = area.x + (area.width - width).max(0) / 2;
    let y = area.y + area.height / 5;
    (x, y)
}

/// The top edge for a window `logical_height` tall whose home is `y`. The
/// launcher grows downwards as it fills; on a short screen a tall view is
/// moved up just far enough to keep its bottom edge on the screen, and goes
/// back home when it shrinks again.
pub fn keep_on_screen(area: WorkArea, y: i32, logical_height: f32) -> i32 {
    let height = (logical_height * area.scale).round() as i32;
    y.min(area.y + area.height - height).max(area.y)
}

pub fn set_clipboard_text(text: &str) -> Result<(), String> {
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let bytes = wide.len() * std::mem::size_of::<u16>();
    // SAFETY: the clipboard owns the global memory once SetClipboardData succeeds;
    // on any failure before that we free it ourselves.
    unsafe {
        OpenClipboard(None).map_err(|e| e.to_string())?;
        let result = (|| {
            EmptyClipboard().map_err(|e| e.to_string())?;
            let mem = GlobalAlloc(GMEM_MOVEABLE, bytes).map_err(|e| e.to_string())?;
            let ptr = GlobalLock(mem) as *mut u16;
            if ptr.is_null() {
                let _ = GlobalFree(Some(mem));
                return Err("GlobalLock failed".to_string());
            }
            std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr, wide.len());
            let _ = GlobalUnlock(mem);
            if let Err(e) = SetClipboardData(u32::from(CF_UNICODETEXT.0), Some(HANDLE(mem.0))) {
                let _ = GlobalFree(Some(mem));
                return Err(e.to_string());
            }
            Ok(())
        })();
        let _ = CloseClipboard();
        result
    }
}

/// Opens a Start-menu app by its Apps-folder id.
pub fn launch_app(app_id: &str) -> Result<(), String> {
    let target = HSTRING::from(format!("shell:AppsFolder\\{app_id}"));
    // SAFETY: all string arguments outlive the call.
    let code = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            &target,
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    // ShellExecute reports success as a value greater than 32.
    if code.0 as isize > 32 {
        Ok(())
    } else {
        Err(format!("ShellExecute failed with code {}", code.0 as isize))
    }
}

fn open_run_key(access: windows::Win32::System::Registry::REG_SAM_FLAGS) -> Option<HKEY> {
    let mut key = HKEY::default();
    // SAFETY: `key` is a valid out-pointer.
    let status = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, RUN_KEY, Some(0), access, &mut key) };
    status.is_ok().then_some(key)
}

/// Registry value name for the login entry; test profiles get their own.
pub fn run_value_name(profile: &str) -> String {
    if profile.is_empty() {
        "Asyar Light".to_string()
    } else {
        format!("Asyar Light ({profile})")
    }
}

/// The command line registered for login: the exe, quoted, plus `--autostart`.
pub fn login_command(exe: &std::path::Path) -> String {
    format!("\"{}\" --autostart", exe.display())
}

pub fn set_launch_at_login(
    enabled: bool,
    exe: &std::path::Path,
    profile: &str,
) -> Result<(), String> {
    let name = HSTRING::from(run_value_name(profile));
    let key = open_run_key(KEY_SET_VALUE).ok_or("cannot open the Run registry key")?;
    // SAFETY: `key` is open; the value buffer is a NUL-terminated UTF-16 string.
    let status = unsafe {
        if enabled {
            let value: Vec<u16> = login_command(exe)
                .encode_utf16()
                .chain(std::iter::once(0))
                .collect();
            let bytes = std::slice::from_raw_parts(value.as_ptr() as *const u8, value.len() * 2);
            RegSetValueExW(key, &name, Some(0), REG_SZ, Some(bytes))
        } else {
            let s = RegDeleteValueW(key, &name);
            // Deleting a value that is already gone is success.
            if s.0 == 2 {
                windows::Win32::Foundation::ERROR_SUCCESS
            } else {
                s
            }
        }
    };
    // SAFETY: closing the key opened above.
    unsafe {
        let _ = RegCloseKey(key);
    }
    status.ok().map_err(|e| e.to_string())
}

pub fn is_launch_at_login(profile: &str) -> bool {
    let name = HSTRING::from(run_value_name(profile));
    let Some(key) = open_run_key(KEY_QUERY_VALUE) else {
        return false;
    };
    let mut size = 0u32;
    // SAFETY: size query only.
    let status = unsafe {
        RegGetValueW(
            key,
            PCWSTR::null(),
            &name,
            RRF_RT_REG_SZ,
            None,
            None,
            Some(&mut size),
        )
    };
    // SAFETY: closing the key opened above.
    unsafe {
        let _ = RegCloseKey(key);
    }
    status.is_ok()
}

/// Whether Windows apps are set to dark mode.
pub fn system_prefers_dark() -> bool {
    let mut value = 1u32;
    let mut size = std::mem::size_of::<u32>() as u32;
    // SAFETY: `value` and `size` are valid out-pointers of the right size.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut value as *mut u32 as *mut c_void),
            Some(&mut size),
        )
    };
    status.is_ok() && value == 0
}

/// The colours of a Windows Contrast theme, as `0xRRGGBB`.
#[derive(Clone, Copy)]
pub struct ContrastColors {
    pub window: u32,
    pub text: u32,
    pub gray: u32,
    pub highlight: u32,
    pub highlight_text: u32,
    pub button: u32,
    pub button_text: u32,
}

/// The Contrast theme's colours, when one is on.
pub fn contrast_colors() -> Option<ContrastColors> {
    use windows::Win32::Graphics::Gdi::{
        GetSysColor, COLOR_BTNFACE, COLOR_BTNTEXT, COLOR_GRAYTEXT, COLOR_HIGHLIGHT,
        COLOR_HIGHLIGHTTEXT, COLOR_WINDOW, COLOR_WINDOWTEXT, SYS_COLOR_INDEX,
    };
    use windows::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
    use windows::Win32::UI::WindowsAndMessaging::{
        SystemParametersInfoW, SPI_GETHIGHCONTRAST, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
    };

    // Debug builds can draw a Contrast palette without changing the
    // system theme: one modelled on "Night sky", whose button text differs
    // from its window text, or with `desert`, a light one.
    #[cfg(debug_assertions)]
    if let Some(preview) = std::env::var_os("ASYAR_LIGHT_CONTRAST_PREVIEW") {
        return Some(if preview == "desert" {
            ContrastColors {
                window: 0xfffaef,
                text: 0x3d3d3d,
                gray: 0x676767,
                highlight: 0x903909,
                highlight_text: 0xfff5e3,
                button: 0xfffaef,
                button_text: 0x202020,
            }
        } else {
            ContrastColors {
                window: 0x000000,
                text: 0xffffff,
                gray: 0xa6a6a6,
                highlight: 0xd6b4fd,
                highlight_text: 0x2b2b2b,
                button: 0x000000,
                button_text: 0xffee32,
            }
        });
    }

    let mut hc = HIGHCONTRASTW {
        cbSize: std::mem::size_of::<HIGHCONTRASTW>() as u32,
        ..Default::default()
    };
    // SAFETY: `hc` is a HIGHCONTRASTW with its size set, as the call expects.
    let read = unsafe {
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            hc.cbSize,
            Some(&mut hc as *mut HIGHCONTRASTW as *mut c_void),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    if read.is_err() || !hc.dwFlags.contains(HCF_HIGHCONTRASTON) {
        return None;
    }
    // Windows gives colours as 0x00BBGGRR.
    let rgb = |index: SYS_COLOR_INDEX| {
        // SAFETY: GetSysColor takes any colour index and has no other inputs.
        let c = unsafe { GetSysColor(index) };
        ((c & 0xff) << 16) | (c & 0xff00) | ((c >> 16) & 0xff)
    };
    Some(ContrastColors {
        window: rgb(COLOR_WINDOW),
        text: rgb(COLOR_WINDOWTEXT),
        gray: rgb(COLOR_GRAYTEXT),
        highlight: rgb(COLOR_HIGHLIGHT),
        highlight_text: rgb(COLOR_HIGHLIGHTTEXT),
        button: rgb(COLOR_BTNFACE),
        button_text: rgb(COLOR_BTNTEXT),
    })
}

/// Outcome of claiming the per-profile single-instance lock.
pub enum Instance {
    /// This is the first instance. Keep the guard alive for the process lifetime.
    Primary(InstanceGuard),
    /// Another instance already runs and has been asked to show itself.
    Secondary,
}

pub struct InstanceGuard {
    _mutex: HANDLE,
    show_event: HANDLE,
}

// SAFETY: kernel object handles may be used from any thread.
unsafe impl Send for InstanceGuard {}

fn instance_names(profile: &str) -> (HSTRING, HSTRING) {
    let suffix = if profile.is_empty() {
        String::new()
    } else {
        format!(".{profile}")
    };
    (
        HSTRING::from(format!("Local\\org.asyar.light{suffix}.instance")),
        HSTRING::from(format!("Local\\org.asyar.light{suffix}.show")),
    )
}

pub fn claim_instance(profile: &str) -> Instance {
    let (mutex_name, event_name) = instance_names(profile);
    // SAFETY: named kernel objects; handles are owned by the guard.
    unsafe {
        let mutex = CreateMutexW(None, true, &mutex_name);
        let already = GetLastError() == ERROR_ALREADY_EXISTS;
        match mutex {
            Ok(mutex) if !already => {
                let show_event = CreateEventW(None, false, false, &event_name).unwrap_or_default();
                Instance::Primary(InstanceGuard {
                    _mutex: mutex,
                    show_event,
                })
            }
            other => {
                if let Ok(m) = other {
                    let _ = CloseHandle(m);
                }
                // Let the running instance take the foreground when it shows.
                let _ = AllowSetForegroundWindow(ASFW_ANY);
                if let Ok(event) = OpenEventW(EVENT_MODIFY_STATE, false, &event_name) {
                    let _ = SetEvent(event);
                    let _ = CloseHandle(event);
                }
                Instance::Secondary
            }
        }
    }
}

impl InstanceGuard {
    /// Calls `on_show` (on a background thread) each time a second launch asks us to show.
    pub fn listen(&self, on_show: impl Fn() + Send + 'static) {
        let event = self.show_event.0 as usize;
        if event == 0 {
            return;
        }
        std::thread::Builder::new()
            .name("instance-listener".into())
            .spawn(move || loop {
                // SAFETY: the event handle lives as long as the guard, which lives for the process.
                let wait = unsafe { WaitForSingleObject(HANDLE(event as *mut c_void), INFINITE) };
                if wait.0 != 0 {
                    return;
                }
                on_show();
            })
            .ok();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launcher_origin_centres_on_the_work_area() {
        let area = WorkArea {
            x: 100,
            y: 0,
            width: 1920,
            height: 1040,
            scale: 1.5,
        };
        let (x, y) = launcher_origin(area, 720.0);
        assert_eq!(x, 100 + (1920 - 1080) / 2);
        assert_eq!(y, 208);
    }

    #[test]
    fn tall_views_move_up_to_stay_on_a_short_screen() {
        let area = WorkArea {
            x: 0,
            y: 40,
            width: 1366,
            height: 728,
            scale: 1.0,
        };
        let home = launcher_origin(area, 720.0).1;
        assert_eq!(home, 40 + 145);
        // Fits below its home position: stays there.
        assert_eq!(keep_on_screen(area, home, 500.0), home);
        // 620 tall would end 37px past the bottom: moved up by exactly that.
        assert_eq!(keep_on_screen(area, home, 620.0), home - 37);
        // Taller than the screen: pinned to the top rather than above it.
        assert_eq!(keep_on_screen(area, home, 900.0), 40);
        // Sizes are logical; the screen is physical.
        let scaled = WorkArea { scale: 1.5, ..area };
        assert_eq!(keep_on_screen(scaled, home, 400.0), 40 + 728 - 600);
    }

    #[test]
    fn launcher_is_a_bare_popup() {
        // What the windowing library asks for: a visible, captioned, resizable window.
        let style = launcher_style(0x16CF_0000);
        assert_eq!(style, 0x9600_0000, "visible popup that clips, nothing else");
        assert_eq!(launcher_style(style), style);
    }

    #[test]
    fn launcher_is_a_tool_window_without_the_raised_edge() {
        // Requested: APPWINDOW | WINDOWEDGE | ACCEPTFILES | TOPMOST.
        let ex_style = launcher_ex_style(0x0004_0118);
        assert_eq!(ex_style, 0x0000_0098, "tool window; always-on-top is kept");
        assert_eq!(launcher_ex_style(ex_style), ex_style);
    }

    #[test]
    fn native_popup_keeps_its_frame_removed_across_style_changes() {
        use windows::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, WINDOW_EX_STYLE, WS_OVERLAPPEDWINDOW,
        };

        // A private, hidden window: no profile, Start menu or network access.
        // Exercise the actual subclass, not just the style bit helpers.
        unsafe {
            let hwnd = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                w!("Asyar frame regression"),
                WS_OVERLAPPEDWINDOW,
                0,
                0,
                100,
                100,
                None,
                None,
                None,
                None,
            )
            .unwrap();
            struct TestWindow(HWND);
            impl Drop for TestWindow {
                fn drop(&mut self) {
                    unsafe {
                        let _ = DestroyWindow(self.0);
                    }
                }
            }
            let _window = TestWindow(hwnd);
            keep_as_launcher_popup(hwnd);
            for _ in 0..3 {
                SetWindowLongPtrW(hwnd, GWL_STYLE, WS_OVERLAPPEDWINDOW.0 as isize);
                SetWindowLongPtrW(hwnd, GWL_EXSTYLE, WS_EX_APPWINDOW.0 as isize);
                // Windows may add clipping bits to a top-level window.
                let style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
                assert_eq!(style & (WS_OVERLAPPEDWINDOW.0 | WS_POPUP.0), WS_POPUP.0);
                assert_eq!(
                    GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32,
                    launcher_ex_style(WS_EX_APPWINDOW.0)
                );
            }
        }
    }

    #[test]
    fn activation_does_not_paint_a_title_bar() {
        use std::sync::atomic::{AtomicIsize, Ordering};
        use windows::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, SendMessageW, WINDOW_EX_STYLE, WS_OVERLAPPEDWINDOW,
        };

        // What reaches the default handling, recorded below the launcher's
        // own subclass. 0 is never the value the subclass should pass on.
        static SEEN: AtomicIsize = AtomicIsize::new(0);
        unsafe extern "system" fn record(
            hwnd: HWND,
            message: u32,
            wparam: WPARAM,
            lparam: LPARAM,
            _id: usize,
            _data: usize,
        ) -> LRESULT {
            if message == WM_NCACTIVATE {
                SEEN.store(lparam.0, Ordering::SeqCst);
            }
            unsafe { DefSubclassProc(hwnd, message, wparam, lparam) }
        }

        unsafe {
            let hwnd = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                w!("Asyar activation regression"),
                WS_OVERLAPPEDWINDOW,
                0,
                0,
                100,
                100,
                None,
                None,
                None,
                None,
            )
            .unwrap();
            struct TestWindow(HWND);
            impl Drop for TestWindow {
                fn drop(&mut self) {
                    unsafe {
                        let _ = DestroyWindow(self.0);
                    }
                }
            }
            let _window = TestWindow(hwnd);
            // Installed first, so it runs after the launcher's subclass.
            assert!(SetWindowSubclass(hwnd, Some(record), 2, 0).as_bool());
            keep_as_launcher_popup(hwnd);
            for active in [1, 0] {
                SEEN.store(0, Ordering::SeqCst);
                SendMessageW(hwnd, WM_NCACTIVATE, Some(WPARAM(active)), Some(LPARAM(0)));
                assert_eq!(
                    SEEN.load(Ordering::SeqCst),
                    -1,
                    "DefWindowProc must be told not to repaint the frame"
                );
            }
        }
    }

    #[test]
    fn cloaked_show_is_revealed_by_its_first_paint() {
        use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
        use windows::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, GetPropW, SendMessageW, WINDOW_EX_STYLE,
            WS_OVERLAPPEDWINDOW,
        };

        unsafe fn cloaked(hwnd: HWND) -> bool {
            let mut value: u32 = 0;
            let _ = unsafe {
                DwmGetWindowAttribute(
                    hwnd,
                    DWMWA_CLOAKED,
                    &mut value as *mut _ as *mut c_void,
                    std::mem::size_of_val(&value) as u32,
                )
            };
            value != 0
        }

        unsafe {
            let hwnd = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                w!("Asyar reveal regression"),
                WS_OVERLAPPEDWINDOW,
                0,
                0,
                100,
                100,
                None,
                None,
                None,
                None,
            )
            .unwrap();
            struct TestWindow(HWND);
            impl Drop for TestWindow {
                fn drop(&mut self) {
                    unsafe {
                        let _ = DestroyWindow(self.0);
                    }
                }
            }
            let _window = TestWindow(hwnd);
            keep_as_launcher_popup(hwnd);
            cloak_until_painted(hwnd);
            assert!(!GetPropW(hwnd, REVEAL_ON_PAINT).is_invalid());
            assert!(cloaked(hwnd), "the window must be cloaked before it shows");
            SendMessageW(hwnd, WM_PAINT, None, None);
            assert!(GetPropW(hwnd, REVEAL_ON_PAINT).is_invalid());
            assert!(!cloaked(hwnd), "the first paint must uncloak the window");
            // Later paints and the fallback leave an uncloaked window alone.
            reveal(hwnd);
            assert!(!cloaked(hwnd));
        }
    }

    #[test]
    fn colorref_is_blue_green_red() {
        assert_eq!(colorref((0x11, 0x22, 0x33)).0, 0x0033_2211);
    }

    #[test]
    fn login_command_quotes_the_exe() {
        let cmd = login_command(std::path::Path::new("C:\\Program Files\\Asyar\\asyar.exe"));
        assert_eq!(cmd, "\"C:\\Program Files\\Asyar\\asyar.exe\" --autostart");
    }

    #[test]
    fn profiles_get_separate_login_entries() {
        assert_eq!(run_value_name(""), "Asyar Light");
        assert_eq!(run_value_name("dev"), "Asyar Light (dev)");
    }

    #[test]
    fn profiles_get_separate_instance_names() {
        let (a, _) = instance_names("");
        let (b, _) = instance_names("audit");
        assert_ne!(a, b);
        assert!(b.to_string().contains(".audit."));
    }
}
