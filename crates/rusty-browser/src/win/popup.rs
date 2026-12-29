//! The borderless window an extension popup is shown in, below the Extensions button
//! (EXTP-02), and the shield widget, below the shield (NOISE-23). It closes when it loses
//! activation (EXTP-03).

use std::cell::RefCell;
use std::collections::HashMap;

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

/// The button a window opens under.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Anchor {
    /// Right-aligned under the Extensions button (EXTP-02).
    Extensions,
    /// Left-aligned under the shield (NOISE-23).
    Shield,
}

thread_local! {
    static ANCHORS: RefCell<HashMap<isize, Anchor>> = RefCell::new(HashMap::new());
}

/// Create the popup window for `view` under `anchor`.
pub fn create(view: ViewId, activate: bool, anchor: Anchor) -> anyhow::Result<HWND> {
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
        ANCHORS.with_borrow_mut(|a| a.insert(hwnd.0 as isize, anchor));
        place(hwnd, INITIAL_SIZE.0, INITIAL_SIZE.1);
        let _ = ShowWindow(hwnd, if activate { SW_SHOW } else { SW_SHOWNOACTIVATE });
        Ok(hwnd)
    }
}

/// Size the popup to `width`×`height` CSS pixels under its button: its right edge under the
/// Extensions button's, or its left edge under the shield's. Returns the client size in
/// physical pixels.
pub fn place(hwnd: HWND, width: u32, height: u32) -> (i32, i32) {
    let Some(controls) = CONTROLS.get() else {
        return (0, 0);
    };
    let anchor = ANCHORS.with_borrow(|a| a.get(&(hwnd.0 as isize)).copied());
    let shield = anchor == Some(Anchor::Shield);
    let button = button_rect(anchor.unwrap_or(Anchor::Extensions));
    // SAFETY: plain reads and a move of our own live window.
    unsafe {
        let dpi = GetDpiForWindow(controls.main).max(96) as i32;
        let w = width as i32 * dpi / 96;
        let h = height as i32 * dpi / 96;
        // WS_BORDER adds one pixel on each side.
        let (outer_w, outer_h) = (w + 2, h + 2);
        let x = if shield {
            button.left
        } else {
            (button.right - outer_w).max(0)
        };
        let _ = SetWindowPos(hwnd, None, x, button.bottom, outer_w, outer_h, SWP_NOZORDER);
        (w, h)
    }
}

/// The screen rectangle of the button a window opens under.
pub fn button_rect(anchor: Anchor) -> RECT {
    let mut rect = RECT::default();
    if let Some(controls) = CONTROLS.get() {
        let button = match anchor {
            Anchor::Extensions => controls.extensions,
            Anchor::Shield => controls.shield,
        };
        // SAFETY: a valid out-pointer and our own live button.
        unsafe {
            let _ = GetWindowRect(button, &mut rect);
        }
    }
    rect
}

pub fn destroy(hwnd: HWND) {
    ANCHORS.with_borrow_mut(|a| a.remove(&(hwnd.0 as isize)));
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
