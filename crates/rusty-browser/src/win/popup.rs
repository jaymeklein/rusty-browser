//! The borderless window an extension popup is shown in, below the Extensions button
//! (EXTP-02). It closes when it loses activation (EXTP-03).

use browser_core::{AppEvent, EngineEvent, ViewId};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{COLOR_WINDOW, GetSysColorBrush};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GWLP_USERDATA, GetWindowLongPtrW,
    GetWindowRect, IDC_ARROW, LoadCursorW, RegisterClassExW, SW_SHOW, SW_SHOWNOACTIVATE,
    SWP_NOZORDER, SetWindowLongPtrW, SetWindowPos, ShowWindow, WA_INACTIVE, WM_ACTIVATE,
    WNDCLASSEXW, WS_BORDER, WS_CLIPCHILDREN, WS_EX_TOOLWINDOW, WS_POPUP,
};
use windows_core::{PCWSTR, w};

use super::{CONTROLS, queue};
use crate::events::Msg;

const CLASS_NAME: PCWSTR = w!("RustyBrowserExtensionPopup");

/// The size a popup opens at before its page reports its content size, in CSS pixels.
pub const INITIAL_SIZE: (u32, u32) = (320, 240);

/// Create the popup window for `view`, right-aligned under the Extensions button.
pub fn create(view: ViewId, activate: bool) -> anyhow::Result<HWND> {
    let controls = CONTROLS
        .get()
        .ok_or_else(|| anyhow::anyhow!("no main window"))?;
    // SAFETY: plain Win32 calls on the UI thread; the window is owned by the main window and
    // destroyed by `destroy`.
    unsafe {
        let instance: HINSTANCE = GetModuleHandleW(None)?.into();
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(popup_proc),
            hInstance: instance,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            hbrBackground: GetSysColorBrush(COLOR_WINDOW),
            lpszClassName: CLASS_NAME,
            ..Default::default()
        };
        let _ = RegisterClassExW(&class);
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            CLASS_NAME,
            w!("Extension"),
            WS_POPUP | WS_BORDER | WS_CLIPCHILDREN,
            0,
            0,
            1,
            1,
            Some(controls.main),
            None,
            Some(instance),
            None,
        )?;
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, view.0 as isize);
        place(hwnd, INITIAL_SIZE.0, INITIAL_SIZE.1);
        let _ = ShowWindow(hwnd, if activate { SW_SHOW } else { SW_SHOWNOACTIVATE });
        Ok(hwnd)
    }
}

/// Size the popup to `width`×`height` CSS pixels, keeping its right edge under the Extensions
/// button's right edge. Returns the client size in physical pixels.
pub fn place(hwnd: HWND, width: u32, height: u32) -> (i32, i32) {
    let Some(controls) = CONTROLS.get() else {
        return (0, 0);
    };
    let mut button = RECT::default();
    // SAFETY: valid out-pointer; both windows are ours and live.
    unsafe {
        let _ = GetWindowRect(controls.extensions, &mut button);
        let dpi = GetDpiForWindow(controls.main).max(96) as i32;
        let w = width as i32 * dpi / 96;
        let h = height as i32 * dpi / 96;
        // WS_BORDER adds one pixel on each side.
        let (outer_w, outer_h) = (w + 2, h + 2);
        let x = (button.right - outer_w).max(0);
        let _ = SetWindowPos(hwnd, None, x, button.bottom, outer_w, outer_h, SWP_NOZORDER);
        (w, h)
    }
}

pub fn destroy(hwnd: HWND) {
    // SAFETY: destroying our own popup window; its web view was dropped first.
    unsafe {
        let _ = DestroyWindow(hwnd);
    }
}

/// Closing on deactivation is the controller's job: it destroys the view and then the window.
unsafe extern "system" fn popup_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_ACTIVATE && (wparam.0 & 0xFFFF) as u32 == WA_INACTIVE {
        // SAFETY: reading the view ID this window was created with.
        let view = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as u64;
        queue(Msg::Core(AppEvent::Engine(
            ViewId(view),
            EngineEvent::PopupClosed,
        )));
    }
    // SAFETY: default handling for every other message.
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}
