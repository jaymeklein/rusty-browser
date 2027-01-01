//! The borderless window an extension popup is shown in, below the Extensions button
//! (EXTP-02), and the shield widget, below the shield (NOISE-23). It closes when it loses
//! activation (EXTP-03).

use std::cell::RefCell;
use std::collections::HashMap;

use browser_core::{AppEvent, EngineEvent, ViewId};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    COLOR_WINDOW, GetMonitorInfoW, GetSysColorBrush, MONITOR_DEFAULTTONEAREST, MONITORINFO,
    MonitorFromWindow,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GWLP_USERDATA, GetWindowLongPtrW,
    GetWindowRect, IDC_ARROW, LoadCursorW, RegisterClassExW, SW_SHOW, SWP_NOZORDER,
    SetWindowLongPtrW, SetWindowPos, ShowWindow, WA_INACTIVE, WM_ACTIVATE, WNDCLASSEXW, WS_BORDER,
    WS_CLIPCHILDREN, WS_EX_TOOLWINDOW, WS_POPUP,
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
        // Tests pass `activate: false` and expect a popup that never appears over another
        // app: keep the window hidden while its page still lays out and reports its size.
        if activate {
            let _ = ShowWindow(hwnd, SW_SHOW);
        }
        Ok(hwnd)
    }
}

/// Size the popup to `width`×`height` CSS pixels under its button: its right edge under the
/// Extensions button's, or its left edge under the shield's, moved and cut to stay on the
/// monitor's work area (NOISE-23). Returns the client size in physical pixels.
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
        let mut monitor = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let work = if GetMonitorInfoW(
            MonitorFromWindow(controls.main, MONITOR_DEFAULTTONEAREST),
            &mut monitor,
        )
        .as_bool()
        {
            monitor.rcWork
        } else {
            RECT {
                left: i32::MIN / 2,
                top: i32::MIN / 2,
                right: i32::MAX / 2,
                bottom: i32::MAX / 2,
            }
        };
        let r = fit(button, (w, h), work, shield);
        let _ = SetWindowPos(
            hwnd,
            None,
            r.left,
            r.top,
            r.right - r.left,
            r.bottom - r.top,
            SWP_NOZORDER,
        );
        // WS_BORDER takes one pixel on each side.
        (r.right - r.left - 2, r.bottom - r.top - 2)
    }
}

/// The popup's outer rectangle for a client size of `w`×`h` under `button`: left-aligned to
/// it for the shield, right-aligned otherwise, then kept inside `work`, moved sideways first
/// and cut in height when it would run off the bottom.
fn fit(button: RECT, (w, h): (i32, i32), work: RECT, shield: bool) -> RECT {
    // WS_BORDER adds one pixel on each side.
    let outer_w = (w + 2).min(work.right - work.left);
    let outer_h = h + 2;
    let x = if shield {
        button.left
    } else {
        button.right - outer_w
    };
    let x = x.min(work.right - outer_w).max(work.left);
    let top = button.bottom.max(work.top);
    let bottom = (top + outer_h).min(work.bottom).max(top + 3);
    RECT {
        left: x,
        top,
        right: x + outer_w,
        bottom,
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
        RECT {
            left,
            top,
            right,
            bottom,
        }
    }

    const SCREEN: RECT = RECT {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1040,
    };

    #[test]
    fn noise_23_the_shield_widget_near_the_right_edge_stays_on_the_screen() {
        let shield = rect(1800, 40, 1850, 70);
        let r = fit(shield, (360, 400), SCREEN, true);
        assert_eq!(r.right, 1920, "{r:?}");
        assert_eq!(r.right - r.left, 362);
        assert_eq!(r.top, 70, "still opens under the shield");
    }

    #[test]
    fn noise_23_the_shield_widget_with_room_opens_left_aligned_under_the_shield() {
        let shield = rect(900, 40, 950, 70);
        assert_eq!(
            fit(shield, (360, 400), SCREEN, true),
            rect(900, 70, 1262, 472)
        );
    }

    #[test]
    fn noise_23_a_widget_taller_than_the_room_below_is_cut_to_the_screen() {
        let shield = rect(900, 900, 950, 930);
        let r = fit(shield, (360, 400), SCREEN, true);
        assert_eq!((r.top, r.bottom), (930, 1040));
    }

    #[test]
    fn extp_02_a_popup_on_a_second_monitor_left_of_the_first_stays_on_it() {
        let work = rect(-1920, 0, 0, 1040);
        let button = rect(-1880, 40, -1850, 70);
        let r = fit(button, (320, 240), work, false);
        assert_eq!(r.left, -1920, "{r:?}");
        assert_eq!(r.right - r.left, 322);
    }
}
