//! The native Win32 browser window (MEM-02): tab strip and address bar drawn by the OS.
//!
//! The window procedure never touches the controller. It lays out the native controls itself
//! and turns user input into queued messages.

use std::cell::{Cell, RefCell};
use std::sync::mpsc::Sender;

use browser_core::{Action, AppEvent, Shell, TabView};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    COLOR_BTNFACE, CreateFontIndirectW, DeleteObject, GetSysColorBrush, HFONT, HGDIOBJ,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::{
    EM_SETSEL, ICC_STANDARD_CLASSES, ICC_TAB_CLASSES, INITCOMMONCONTROLSEX, InitCommonControlsEx,
    TCIF_TEXT, TCITEMW, TCM_DELETEALLITEMS, TCM_INSERTITEMW, TCM_SETCURSEL, TCS_FOCUSNEVER,
    WC_TABCONTROLW,
};
use windows::Win32::UI::HiDpi::{GetDpiForWindow, SystemParametersInfoForDpi};
use windows::Win32::UI::Input::KeyboardAndMouse::{SetFocus, VK_RETURN};
use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    CS_HREDRAW, CS_VREDRAW, CW_USEDEFAULT, CreateWindowExW, DefWindowProcW, DestroyWindow,
    ES_AUTOHSCROLL, GetClientRect, GetWindowTextLengthW, GetWindowTextW, IDC_ARROW, LoadCursorW,
    MoveWindow, NONCLIENTMETRICSW, PostQuitMessage, RegisterClassExW, SPI_GETNONCLIENTMETRICS,
    SWP_NOACTIVATE, SWP_NOZORDER, SendMessageW, SetWindowPos, SetWindowTextW, WINDOW_EX_STYLE,
    WINDOW_STYLE, WM_CHAR, WM_CLOSE, WM_DESTROY, WM_DPICHANGED, WM_KEYDOWN, WM_SETFONT, WM_SIZE,
    WNDCLASSEXW, WS_CHILD, WS_CLIPCHILDREN, WS_CLIPSIBLINGS, WS_EX_CLIENTEDGE, WS_OVERLAPPEDWINDOW,
    WS_TABSTOP, WS_VISIBLE,
};
use windows_core::{HSTRING, PCWSTR, PWSTR, w};

use crate::events::{EventSink, Msg, WM_APP_WAKE};

const CLASS_NAME: PCWSTR = w!("RustyBrowserMainWindow");

/// Logical (96-dpi) sizes of the browser chrome.
const TAB_STRIP_HEIGHT: i32 = 28;
const TOOLBAR_HEIGHT: i32 = 34;
const MARGIN: i32 = 4;

/// The native controls of the main window.
#[derive(Debug, Clone, Copy)]
pub struct Controls {
    pub main: HWND,
    pub tabs: HWND,
    pub address: HWND,
    font: HFONT,
}

thread_local! {
    static CONTROLS: Cell<Option<Controls>> = const { Cell::new(None) };
    static SINK: RefCell<Option<EventSink>> = const { RefCell::new(None) };
    static ON_WAKE: Cell<Option<fn()>> = const { Cell::new(None) };
}

/// Register the function the window procedure calls on [`WM_APP_WAKE`].
pub fn set_wake_handler(handler: fn()) {
    ON_WAKE.set(Some(handler));
}

fn queue(msg: Msg) {
    SINK.with_borrow(|sink| {
        if let Some(sink) = sink {
            sink.send(msg);
        }
    });
}

/// Create the (hidden) main window and its controls. Input is queued on `tx`.
pub fn create_main_window(tx: Sender<Msg>) -> anyhow::Result<Controls> {
    // SAFETY: plain Win32 calls on the UI thread with valid, live arguments; every handle
    // created here is owned by the main window and destroyed with it.
    unsafe {
        let icc = INITCOMMONCONTROLSEX {
            dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_TAB_CLASSES | ICC_STANDARD_CLASSES,
        };
        let _ = InitCommonControlsEx(&icc);
        let instance = GetModuleHandleW(None)?;
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(main_proc),
            hInstance: instance.into(),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            hbrBackground: GetSysColorBrush(COLOR_BTNFACE),
            lpszClassName: CLASS_NAME,
            ..Default::default()
        };
        // Registering twice (a second window in tests) fails harmlessly with "class exists".
        let _ = RegisterClassExW(&class);
        let main = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            CLASS_NAME,
            w!("Rusty Browser"),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            1280,
            860,
            None,
            None,
            Some(instance.into()),
            None,
        )?;
        SINK.set(Some(EventSink::new(tx, main)));
        let tabs = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            WC_TABCONTROLW,
            w!(""),
            WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS | WINDOW_STYLE(TCS_FOCUSNEVER),
            0,
            0,
            0,
            0,
            Some(main),
            None,
            Some(instance.into()),
            None,
        )?;
        let address = CreateWindowExW(
            WS_EX_CLIENTEDGE,
            w!("EDIT"),
            w!(""),
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(ES_AUTOHSCROLL as u32),
            0,
            0,
            0,
            0,
            Some(main),
            None,
            Some(instance.into()),
            None,
        )?;
        let _ = SetWindowSubclass(address, Some(address_proc), 1, 0);
        let controls = Controls {
            main,
            tabs,
            address,
            font: HFONT::default(),
        };
        let controls = apply_font(controls);
        CONTROLS.set(Some(controls));
        layout(controls);
        Ok(controls)
    }
}

/// The part of the client area where web content goes, in physical pixels.
pub fn content_rect(controls: &Controls) -> RECT {
    let mut client = RECT::default();
    // SAFETY: `client` is a valid out-pointer and `main` is a live window.
    unsafe {
        let _ = GetClientRect(controls.main, &mut client);
    }
    let top = scale(controls.main, TAB_STRIP_HEIGHT + TOOLBAR_HEIGHT);
    RECT {
        left: 0,
        top,
        right: client.right,
        bottom: client.bottom.max(top),
    }
}

fn scale(hwnd: HWND, logical: i32) -> i32 {
    // SAFETY: GetDpiForWindow only reads window state.
    let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
    logical * dpi as i32 / 96
}

fn layout(c: Controls) {
    let mut client = RECT::default();
    // SAFETY: valid out-pointer; all handles are live children of `main`.
    unsafe {
        let _ = GetClientRect(c.main, &mut client);
        let width = client.right;
        let tabs_h = scale(c.main, TAB_STRIP_HEIGHT);
        let bar_h = scale(c.main, TOOLBAR_HEIGHT);
        let margin = scale(c.main, MARGIN);
        let _ = MoveWindow(c.tabs, 0, 0, width, tabs_h, true);
        let _ = MoveWindow(
            c.address,
            margin,
            tabs_h + margin,
            (width - 2 * margin).max(0),
            bar_h - 2 * margin,
            true,
        );
    }
}

/// Create the message font for the window's DPI and give it to every control.
fn apply_font(mut c: Controls) -> Controls {
    // SAFETY: `metrics` is a correctly sized out-struct; the old font is deleted only after the
    // controls have been given the new one.
    unsafe {
        let dpi = GetDpiForWindow(c.main).max(96);
        let mut metrics = NONCLIENTMETRICSW {
            cbSize: size_of::<NONCLIENTMETRICSW>() as u32,
            ..Default::default()
        };
        if SystemParametersInfoForDpi(
            SPI_GETNONCLIENTMETRICS.0,
            metrics.cbSize,
            Some(&mut metrics as *mut _ as *mut _),
            0,
            dpi,
        )
        .is_ok()
        {
            let font = CreateFontIndirectW(&metrics.lfMessageFont);
            for hwnd in [c.tabs, c.address] {
                SendMessageW(
                    hwnd,
                    WM_SETFONT,
                    Some(WPARAM(font.0 as usize)),
                    Some(LPARAM(1)),
                );
            }
            if !c.font.is_invalid() {
                let _ = DeleteObject(HGDIOBJ(c.font.0));
            }
            c.font = font;
        }
    }
    c
}

fn window_text(hwnd: HWND) -> String {
    // SAFETY: the buffer is sized from the control's own text length plus the terminator.
    unsafe {
        let len = GetWindowTextLengthW(hwnd).max(0) as usize;
        let mut buf = vec![0u16; len + 1];
        let copied = GetWindowTextW(hwnd, &mut buf).max(0) as usize;
        String::from_utf16_lossy(&buf[..copied])
    }
}

unsafe extern "system" fn main_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_SIZE => {
            if let Some(c) = CONTROLS.get() {
                layout(c);
            }
            queue(Msg::Resized);
            LRESULT(0)
        }
        WM_DPICHANGED => {
            // SAFETY: for WM_DPICHANGED, lparam points to the suggested window RECT.
            unsafe {
                let r = *(lparam.0 as *const RECT);
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
            if let Some(c) = CONTROLS.get() {
                let c = apply_font(c);
                CONTROLS.set(Some(c));
                layout(c);
            }
            queue(Msg::Resized);
            LRESULT(0)
        }
        WM_APP_WAKE => {
            if let Some(handler) = ON_WAKE.get() {
                handler();
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            // SAFETY: destroying our own top-level window.
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            // SAFETY: ends this thread's message loop.
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        // SAFETY: default handling for every other message.
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

unsafe extern "system" fn address_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    match msg {
        WM_KEYDOWN if wparam.0 == usize::from(VK_RETURN.0) => {
            queue(Msg::Core(AppEvent::Action(Action::Submit(window_text(
                hwnd,
            )))));
            LRESULT(0)
        }
        // Swallow the Enter character so the edit control does not beep.
        WM_CHAR if wparam.0 == 0x0D => LRESULT(0),
        // SAFETY: default handling by the edit control.
        _ => unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) },
    }
}

/// Implements [`Shell`] on the native controls.
#[derive(Debug)]
pub struct Win32Shell {
    controls: Controls,
}

impl Win32Shell {
    pub fn new(controls: Controls) -> Self {
        Self { controls }
    }
}

impl Shell for Win32Shell {
    fn set_tabs(&mut self, tabs: &[TabView], active: usize) {
        let hwnd = self.controls.tabs;
        // SAFETY: each TCITEMW points at a NUL-terminated buffer that lives across the call.
        unsafe {
            SendMessageW(hwnd, TCM_DELETEALLITEMS, None, None);
            for (index, tab) in tabs.iter().enumerate() {
                let mut text: Vec<u16> = tab.label.encode_utf16().chain(Some(0)).collect();
                let item = TCITEMW {
                    mask: TCIF_TEXT,
                    pszText: PWSTR(text.as_mut_ptr()),
                    ..Default::default()
                };
                SendMessageW(
                    hwnd,
                    TCM_INSERTITEMW,
                    Some(WPARAM(index)),
                    Some(LPARAM(&item as *const _ as isize)),
                );
            }
            SendMessageW(hwnd, TCM_SETCURSEL, Some(WPARAM(active)), None);
        }
    }

    fn set_address(&mut self, text: &str) {
        // SAFETY: the HSTRING outlives the call.
        unsafe {
            let _ = SetWindowTextW(self.controls.address, &HSTRING::from(text));
        }
    }

    fn focus_address(&mut self, select_all: bool) {
        // SAFETY: focusing and selecting in our own live edit control.
        unsafe {
            let _ = SetFocus(Some(self.controls.address));
            if select_all {
                SendMessageW(
                    self.controls.address,
                    EM_SETSEL,
                    Some(WPARAM(0)),
                    Some(LPARAM(-1)),
                );
            }
        }
    }
}
