//! The native Win32 browser window (MEM-02): tab strip, buttons and address bar drawn by the OS.
//!
//! The window procedure never touches the controller. It lays out the native controls itself
//! and turns user input into queued messages.

use std::cell::{Cell, RefCell};
use std::sync::mpsc::Sender;

use browser_core::keys::{self, Key};
use browser_core::{Action, AppEvent, MenuAt, MenuItem, Shell, TabView};
use std::sync::atomic::{AtomicU64, Ordering};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    COLOR_BTNFACE, ClientToScreen, CreateFontIndirectW, DeleteObject, GetSysColorBrush, HFONT,
    HGDIOBJ,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::UI::Controls::{
    EM_SETSEL, ICC_BAR_CLASSES, ICC_STANDARD_CLASSES, ICC_TAB_CLASSES, INITCOMMONCONTROLSEX,
    InitCommonControlsEx, NMHDR, SB_SETTEXTW, STATUSCLASSNAMEW, TCHITTESTINFO, TCIF_TEXT, TCITEMW,
    TCM_DELETEALLITEMS, TCM_GETCURSEL, TCM_HITTEST, TCM_INSERTITEMW, TCM_SETCURSEL, TCN_SELCHANGE,
    TCS_FOCUSNEVER, TOOLTIPS_CLASSW, TTF_SUBCLASS, TTM_ADDTOOLW, TTM_NEWTOOLRECTW,
    TTM_UPDATETIPTEXTW, TTS_ALWAYSTIP, TTS_NOPREFIX, TTTOOLINFOW, WC_TABCONTROLW,
};
use windows::Win32::UI::HiDpi::{GetDpiForWindow, SystemParametersInfoForDpi};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    EnableWindow, GetKeyState, SetFocus, VK_CONTROL, VK_MENU, VK_RETURN, VK_SHIFT,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};

/// When Rusty last stopped being the foreground app, in ticks; 0 is "at boot" (NOISE-14).
static LEFT_AT: AtomicU64 = AtomicU64::new(0);

use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, BS_PUSHBUTTON, CS_HREDRAW, CS_VREDRAW, CW_USEDEFAULT, CreatePopupMenu,
    CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow, ES_AUTOHSCROLL, GetClientRect,
    GetForegroundWindow, GetWindowRect, GetWindowTextLengthW, GetWindowTextW, HMENU, IDC_ARROW,
    IDYES, IsChild, IsWindowVisible, KillTimer, LoadCursorW, MB_DEFBUTTON2, MB_ICONQUESTION,
    MB_YESNO, MF_GRAYED, MF_STRING, MSG, MessageBoxW, MoveWindow, NONCLIENTMETRICSW, PostMessageW,
    PostQuitMessage, RegisterClassExW, SPI_GETNONCLIENTMETRICS, SW_HIDE, SW_SHOWNA, SWP_NOACTIVATE,
    SWP_NOZORDER, SendMessageW, SetTimer, SetWindowPos, SetWindowTextW, ShowWindow, TPM_RETURNCMD,
    TPM_RIGHTALIGN, TPM_RIGHTBUTTON, TPM_TOPALIGN, TrackPopupMenu, WINDOW_EX_STYLE, WINDOW_STYLE,
    WM_ACTIVATEAPP, WM_CHAR, WM_CLOSE, WM_COMMAND, WM_DESTROY, WM_DPICHANGED, WM_KEYDOWN,
    WM_MBUTTONUP, WM_NOTIFY, WM_RBUTTONUP, WM_SETFONT, WM_SIZE, WM_SYSKEYDOWN, WM_TIMER,
    WNDCLASSEXW, WS_CHILD, WS_CLIPCHILDREN, WS_CLIPSIBLINGS, WS_EX_CLIENTEDGE, WS_OVERLAPPEDWINDOW,
    WS_POPUP, WS_TABSTOP, WS_VISIBLE,
};
use windows_core::{HSTRING, PCWSTR, PWSTR, w};

use crate::events::{EventSink, Msg, WM_APP_WAKE};

pub mod popup;

const CLASS_NAME: PCWSTR = w!("RustyBrowserMainWindow");

/// Logical (96-dpi) sizes of the browser chrome.
const TAB_STRIP_HEIGHT: i32 = 28;
const TOOLBAR_HEIGHT: i32 = 34;
const BUTTON_WIDTH: i32 = 32;
const MARGIN: i32 = 4;

/// Control IDs, delivered with WM_COMMAND.
const ID_TABS: u16 = 100;
const ID_BACK: u16 = 101;
const ID_FORWARD: u16 = 102;
const ID_RELOAD: u16 = 103;
const ID_NEW_TAB: u16 = 104;
const ID_CLOSE_TAB: u16 = 105;
const ID_STAR: u16 = 108;
const ID_ADDRESS: u16 = 106;
const ID_STATUS: u16 = 107;
const ID_EXTENSIONS: u16 = 109;
const ID_SHIELD: u16 = 110;
const ID_PAGES: u16 = 111;

/// Edit-control notification codes (HIWORD of WM_COMMAND's wparam).
const EN_SETFOCUS: u16 = 0x0100;
const EN_KILLFOCUS: u16 = 0x0200;
const EN_CHANGE: u16 = 0x0300;

const RELOAD_GLYPH: &str = "⟳";
const STAR_EMPTY: &str = "☆";
const STAR_FILLED: &str = "★";
/// The Extensions toolbar button (EXTP-01).
const EXTENSIONS_GLYPH: &str = "🧩";
/// Opens the menu of internal pages: history, bookmarks, extensions, settings.
const PAGES_GLYPH: &str = "☰";
/// The shield: blocking on this site, or paused (ADB-08, ADB-09).
const SHIELD_ON: &str = "🛡";
const SHIELD_OFF: &str = "⊘";

/// The 15-second tick that drives the memory policy and later the history flush.
const TICK_TIMER: usize = 1;
/// A one-shot timer for `Shell::wake_in` (ADN-03).
const WAKE_TIMER: usize = 2;
/// The shield's tooltip tool, a rectangle of the main window (ADN-06).
const SHIELD_TIP_TOOL: usize = 1;
const TICK_MS: u32 = 15_000;

/// Tab right-click menu (MEM-10).
pub const KEEP_AWAKE_ON: &str = "Keep this tab awake";
pub const KEEP_AWAKE_OFF: &str = "Allow this tab to sleep";
/// Shown before the label of a kept-awake tab.
pub const KEPT_AWAKE_MARK: &str = "☀ ";
const STOP_GLYPH: &str = "✕";

/// The native controls of the main window.
#[derive(Debug, Clone, Copy)]
pub struct Controls {
    pub main: HWND,
    pub tabs: HWND,
    pub address: HWND,
    back: HWND,
    forward: HWND,
    reload: HWND,
    new_tab: HWND,
    /// Bookmarks the active page (BOOK-01, BOOK-02).
    star: HWND,
    /// Opens the Extensions menu (EXT-01, EXTP-01).
    extensions: HWND,
    /// Pauses or resumes ad blocking on this site (ADB-08, ADB-09).
    shield: HWND,
    /// The shield's tooltip. A disabled button gets no mouse messages, so the tool is the
    /// shield's rectangle on the main window (ADN-06).
    shield_tip: HWND,
    /// Opens the menu of internal pages.
    pages: HWND,
    close_tab: HWND,
    /// Shows DATA-02 and DATA-04 messages; hidden while there is none.
    status: HWND,
    font: HFONT,
}

impl Controls {
    fn children(&self) -> [HWND; 12] {
        [
            self.status,
            self.pages,
            self.star,
            self.shield,
            self.extensions,
            self.tabs,
            self.address,
            self.back,
            self.forward,
            self.reload,
            self.new_tab,
            self.close_tab,
        ]
    }
}

thread_local! {
    static CONTROLS: Cell<Option<Controls>> = const { Cell::new(None) };
    static SINK: RefCell<Option<EventSink>> = const { RefCell::new(None) };
    static ON_WAKE: Cell<Option<fn()>> = const { Cell::new(None) };
    /// Set while the browser itself writes the address bar, so EN_CHANGE is not a user edit.
    static WRITING_ADDRESS: Cell<bool> = const { Cell::new(false) };
    /// Which tabs are kept awake, in strip order, for the tab right-click menu (MEM-10).
    static KEPT_AWAKE: RefCell<Vec<bool>> = const { RefCell::new(Vec::new()) };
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

fn queue_action(action: Action) {
    queue(Msg::Core(AppEvent::Action(action)));
}

/// The current modifier state for a key press.
pub fn key_with_modifiers(vk: u16) -> Key {
    // SAFETY: GetKeyState only reads this thread's keyboard state.
    let down = |k: u16| unsafe { GetKeyState(i32::from(k)) } < 0;
    Key {
        vk,
        ctrl: down(VK_CONTROL.0),
        shift: down(VK_SHIFT.0),
        alt: down(VK_MENU.0),
    }
}

/// Handle a browser shortcut typed while a native control has focus (NAV-06, NAV-08, TAB-02,
/// TAB-03, TAB-05). Returns true when the message was consumed.
pub fn translate_shortcut(msg: &MSG) -> bool {
    if msg.message != WM_KEYDOWN && msg.message != WM_SYSKEYDOWN {
        return false;
    }
    let Some(c) = CONTROLS.get() else {
        return false;
    };
    // SAFETY: IsChild only reads window relationships.
    let ours = msg.hwnd == c.main || unsafe { IsChild(c.main, msg.hwnd) }.as_bool();
    if !ours {
        return false;
    }
    match keys::shortcut(key_with_modifiers(msg.wParam.0 as u16)) {
        Some(action) => {
            queue_action(action);
            true
        }
        None => false,
    }
}

fn child(
    instance: HINSTANCE,
    parent: HWND,
    class: PCWSTR,
    text: &str,
    style: WINDOW_STYLE,
    ex_style: WINDOW_EX_STYLE,
    id: u16,
) -> windows_core::Result<HWND> {
    // SAFETY: creates a child of a live window; the HSTRING outlives the call.
    unsafe {
        CreateWindowExW(
            ex_style,
            class,
            &HSTRING::from(text),
            WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS | style,
            0,
            0,
            0,
            0,
            Some(parent),
            Some(HMENU(usize::from(id) as _)),
            Some(instance),
            None,
        )
    }
}

/// Create the (hidden) main window and its controls. Input is queued on `tx`.
pub fn create_main_window(tx: Sender<Msg>) -> anyhow::Result<Controls> {
    // SAFETY: plain Win32 calls on the UI thread with valid, live arguments; every handle
    // created here is owned by the main window and destroyed with it.
    unsafe {
        let icc = INITCOMMONCONTROLSEX {
            dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_TAB_CLASSES | ICC_STANDARD_CLASSES | ICC_BAR_CLASSES,
        };
        let _ = InitCommonControlsEx(&icc);
        let instance: HINSTANCE = GetModuleHandleW(None)?.into();
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(main_proc),
            hInstance: instance,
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
            Some(instance),
            None,
        )?;
        SINK.set(Some(EventSink::new(tx, main)));
        // The memory policy runs on this tick (MEM-03, MEM-04).
        SetTimer(Some(main), TICK_TIMER, TICK_MS, None);
        let plain = WINDOW_EX_STYLE(0);
        let button = WS_TABSTOP | WINDOW_STYLE(BS_PUSHBUTTON as u32);
        let tab_style = WINDOW_STYLE(TCS_FOCUSNEVER);
        let tabs = child(
            instance,
            main,
            WC_TABCONTROLW,
            "",
            tab_style,
            plain,
            ID_TABS,
        )?;
        let back = child(instance, main, w!("BUTTON"), "←", button, plain, ID_BACK)?;
        let forward = child(instance, main, w!("BUTTON"), "→", button, plain, ID_FORWARD)?;
        let reload = child(
            instance,
            main,
            w!("BUTTON"),
            RELOAD_GLYPH,
            button,
            plain,
            ID_RELOAD,
        )?;
        let new_tab = child(instance, main, w!("BUTTON"), "+", button, plain, ID_NEW_TAB)?;
        let close_tab = child(
            instance,
            main,
            w!("BUTTON"),
            "✕",
            button,
            plain,
            ID_CLOSE_TAB,
        )?;
        let star = child(
            instance,
            main,
            w!("BUTTON"),
            STAR_EMPTY,
            button,
            plain,
            ID_STAR,
        )?;
        let extensions = child(
            instance,
            main,
            w!("BUTTON"),
            EXTENSIONS_GLYPH,
            button,
            plain,
            ID_EXTENSIONS,
        )?;
        let shield = child(
            instance,
            main,
            w!("BUTTON"),
            SHIELD_ON,
            button,
            plain,
            ID_SHIELD,
        )?;
        let pages = child(
            instance,
            main,
            w!("BUTTON"),
            PAGES_GLYPH,
            button,
            plain,
            ID_PAGES,
        )?;
        let edit_style = WS_TABSTOP | WINDOW_STYLE(ES_AUTOHSCROLL as u32);
        let address = child(
            instance,
            main,
            w!("EDIT"),
            "",
            edit_style,
            WS_EX_CLIENTEDGE,
            ID_ADDRESS,
        )?;
        let _ = SetWindowSubclass(address, Some(address_proc), 1, 0);
        let _ = SetWindowSubclass(tabs, Some(tabs_proc), 2, 0);
        let status = child(
            instance,
            main,
            STATUSCLASSNAMEW,
            "",
            WINDOW_STYLE(0),
            plain,
            ID_STATUS,
        )?;
        let _ = ShowWindow(status, SW_HIDE);
        let shield_tip = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            TOOLTIPS_CLASSW,
            None,
            WS_POPUP | WINDOW_STYLE(TTS_ALWAYSTIP | TTS_NOPREFIX),
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            Some(main),
            None,
            Some(instance),
            None,
        )?;
        let mut empty = [0u16];
        let tool = shield_tool(main, RECT::default(), PWSTR(empty.as_mut_ptr()));
        SendMessageW(
            shield_tip,
            TTM_ADDTOOLW,
            None,
            Some(LPARAM(&raw const tool as isize)),
        );
        let controls = Controls {
            main,
            tabs,
            address,
            back,
            forward,
            reload,
            new_tab,
            star,
            extensions,
            shield,
            shield_tip,
            pages,
            close_tab,
            status,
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
    let mut bottom = client.bottom;
    // SAFETY: reading our own status bar's visibility and size.
    unsafe {
        if IsWindowVisible(controls.status).as_bool() {
            let mut bar = RECT::default();
            if GetWindowRect(controls.status, &mut bar).is_ok() {
                bottom -= bar.bottom - bar.top;
            }
        }
    }
    RECT {
        left: 0,
        top,
        right: client.right,
        bottom: bottom.max(top),
    }
}

fn scale(hwnd: HWND, logical: i32) -> i32 {
    // SAFETY: GetDpiForWindow only reads window state.
    let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
    logical * dpi as i32 / 96
}

/// The shield's tooltip tool on `main`, without the v6-only last field, so it also works where
/// common controls 5 load (a test executable without the manifest).
fn shield_tool(main: HWND, rect: RECT, text: PWSTR) -> TTTOOLINFOW {
    TTTOOLINFOW {
        cbSize: (size_of::<TTTOOLINFOW>() - size_of::<*mut core::ffi::c_void>()) as u32,
        uFlags: TTF_SUBCLASS,
        hwnd: main,
        uId: SHIELD_TIP_TOOL,
        rect,
        lpszText: text,
        ..Default::default()
    }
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
        let button = scale(c.main, BUTTON_WIDTH);
        let strip_w = (width - 2 * button - margin).max(0);
        let _ = MoveWindow(c.tabs, 0, 0, strip_w, tabs_h, true);
        let _ = MoveWindow(c.new_tab, strip_w, 1, button, tabs_h - 2, true);
        let _ = MoveWindow(c.close_tab, strip_w + button, 1, button, tabs_h - 2, true);
        let row_y = tabs_h + margin;
        let row_h = bar_h - 2 * margin;
        for (i, hwnd) in [c.back, c.forward, c.reload].into_iter().enumerate() {
            let x = margin + i as i32 * (button + margin);
            let _ = MoveWindow(hwnd, x, row_y, button, row_h, true);
        }
        let address_x = margin + 3 * (button + margin);
        let address_w = (width - address_x - 5 * margin - 5 * button).max(0);
        let _ = MoveWindow(c.address, address_x, row_y, address_w, row_h, true);
        let star_x = address_x + address_w + margin;
        let _ = MoveWindow(c.star, star_x, row_y, button, row_h, true);
        let shield_x = star_x + button + margin;
        let shield_w = 2 * button;
        let _ = MoveWindow(c.shield, shield_x, row_y, shield_w, row_h, true);
        let rect = RECT {
            left: shield_x,
            top: row_y,
            right: shield_x + shield_w,
            bottom: row_y + row_h,
        };
        let tool = shield_tool(c.main, rect, PWSTR::null());
        SendMessageW(
            c.shield_tip,
            TTM_NEWTOOLRECTW,
            None,
            Some(LPARAM(&raw const tool as isize)),
        );
        let extensions_x = shield_x + shield_w + margin;
        let _ = MoveWindow(c.extensions, extensions_x, row_y, button, row_h, true);
        let pages_x = extensions_x + button + margin;
        let _ = MoveWindow(c.pages, pages_x, row_y, button, row_h, true);
        // The status bar sizes and places itself on WM_SIZE.
        SendMessageW(c.status, WM_SIZE, None, None);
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
            for hwnd in c.children() {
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

fn on_command(id: u16, code: u16) {
    let action = match (id, code) {
        (ID_BACK, _) => Action::Back,
        (ID_FORWARD, _) => Action::Forward,
        (ID_RELOAD, _) => Action::ReloadOrStop,
        (ID_NEW_TAB, _) => Action::NewTab,
        (ID_CLOSE_TAB, _) => Action::CloseActive,
        (ID_STAR, _) => Action::ToggleBookmark,
        (ID_EXTENSIONS, _) => Action::OpenExtensionsMenu,
        (ID_SHIELD, _) => Action::ToggleShield,
        (ID_PAGES, _) => Action::OpenPagesMenu,
        (ID_ADDRESS, EN_SETFOCUS) => Action::AddressFocused,
        (ID_ADDRESS, EN_KILLFOCUS) => Action::AddressBlurred,
        (ID_ADDRESS, EN_CHANGE) if !WRITING_ADDRESS.get() => Action::AddressEdited,
        _ => return,
    };
    queue_action(action);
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
        WM_COMMAND => {
            on_command(
                (wparam.0 & 0xFFFF) as u16,
                ((wparam.0 >> 16) & 0xFFFF) as u16,
            );
            LRESULT(0)
        }
        WM_NOTIFY => {
            // SAFETY: for WM_NOTIFY, lparam points to an NMHDR owned by the sender.
            let header = unsafe { &*(lparam.0 as *const NMHDR) };
            if let Some(c) = CONTROLS.get()
                && header.hwndFrom == c.tabs
                && header.code == TCN_SELCHANGE
            {
                // SAFETY: querying our own tab control.
                let index = unsafe { SendMessageW(c.tabs, TCM_GETCURSEL, None, None) }.0;
                if index >= 0 {
                    queue_action(Action::SelectAt(index as usize));
                }
            }
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == TICK_TIMER => {
            queue(Msg::Core(AppEvent::Tick));
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == WAKE_TIMER => {
            // SAFETY: stopping our own one-shot timer on our own window.
            unsafe {
                let _ = KillTimer(Some(hwnd), WAKE_TIMER);
            }
            queue(Msg::Core(AppEvent::Tick));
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
        WM_ACTIVATEAPP => {
            // Rusty stopped being the foreground app: idle counts from here (NOISE-14).
            if wparam.0 == 0 {
                // SAFETY: reads the system tick counter.
                LEFT_AT.store(unsafe { GetTickCount64() }, Ordering::Relaxed);
            }
            // SAFETY: default handling of a message for our own window.
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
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
            queue_action(Action::Submit(window_text(hwnd)));
            LRESULT(0)
        }
        // Swallow the Enter character so the edit control does not beep.
        WM_CHAR if wparam.0 == 0x0D => LRESULT(0),
        // SAFETY: default handling by the edit control.
        _ => unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) },
    }
}

/// Middle-clicking a tab closes it (TAB-03).
unsafe extern "system" fn tabs_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    match msg {
        WM_MBUTTONUP => {
            if let Some(index) = tab_at(hwnd, lparam) {
                queue_action(Action::CloseAt(index));
            }
            return LRESULT(0);
        }
        WM_RBUTTONUP => {
            if let Some(index) = tab_at(hwnd, lparam) {
                tab_menu(hwnd, lparam, index);
            }
            return LRESULT(0);
        }
        _ => {}
    }
    // SAFETY: default handling by the tab control.
    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}

/// The tab under a mouse position given in client coordinates of the tab control.
fn tab_at(tabs: HWND, lparam: LPARAM) -> Option<usize> {
    let mut hit = TCHITTESTINFO {
        pt: point(lparam),
        ..Default::default()
    };
    let hit_ptr = LPARAM(&mut hit as *mut _ as isize);
    // SAFETY: `hit` lives across the call to our own tab control.
    let index = unsafe { SendMessageW(tabs, TCM_HITTEST, None, Some(hit_ptr)) }.0;
    usize::try_from(index).ok()
}

fn point(lparam: LPARAM) -> POINT {
    POINT {
        x: (lparam.0 & 0xFFFF) as i16 as i32,
        y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
    }
}

/// The tab's right-click menu: keep it awake or let it sleep (MEM-10), or close it.
fn tab_menu(tabs: HWND, lparam: LPARAM, index: usize) {
    const KEEP: usize = 1;
    const CLOSE: usize = 2;
    let kept = KEPT_AWAKE.with_borrow(|k| k.get(index).copied().unwrap_or(false));
    let label = if kept { KEEP_AWAKE_OFF } else { KEEP_AWAKE_ON };
    let mut at = point(lparam);
    // SAFETY: the menu is created, shown modally and destroyed here; strings outlive the calls.
    let choice = unsafe {
        let _ = ClientToScreen(tabs, &mut at);
        let Ok(menu) = CreatePopupMenu() else { return };
        let _ = AppendMenuW(menu, MF_STRING, KEEP, &HSTRING::from(label));
        let _ = AppendMenuW(menu, MF_STRING, CLOSE, w!("Close tab"));
        let owner = CONTROLS.get().map_or(tabs, |c| c.main);
        let flags = TPM_RETURNCMD | TPM_RIGHTBUTTON;
        let choice = TrackPopupMenu(menu, flags, at.x, at.y, None, owner, None).0 as usize;
        let _ = DestroyMenu(menu);
        choice
    };
    match choice {
        KEEP => queue_action(Action::ToggleKeepAwake(index)),
        CLOSE => queue_action(Action::CloseAt(index)),
        _ => {}
    }
}

/// The tab-strip text: kept-awake tabs carry a marker (MEM-10).
fn strip_label(tab: &TabView) -> String {
    if tab.kept_awake {
        format!("{KEPT_AWAKE_MARK}{}", tab.label)
    } else {
        tab.label.clone()
    }
}

/// Implements [`Shell`] on the native controls.
#[derive(Debug)]
pub struct Win32Shell {
    controls: Controls,
    /// The shield's glyph and count, which share its label (NOISE-22).
    shield_glyph: &'static str,
    shield_count: Option<u32>,
}

impl Win32Shell {
    pub fn new(controls: Controls) -> Self {
        Self {
            controls,
            shield_glyph: SHIELD_ON,
            shield_count: None,
        }
    }

    fn label_shield(&self) {
        let text = match self.shield_count {
            Some(n) => format!("{} {}", self.shield_glyph, browser_core::stats::badge(n)),
            None => self.shield_glyph.to_owned(),
        };
        // SAFETY: relabelling our own button; the HSTRING outlives the call.
        unsafe {
            let _ = SetWindowTextW(self.controls.shield, &HSTRING::from(text));
        }
    }
}

/// Return the process heap's free memory to the system, as far as it can be.
pub fn compact_heap() {
    use windows::Win32::System::Memory::{GetProcessHeap, HEAP_FLAGS, HeapCompact};
    // SAFETY: the process heap handle from the system; compaction only frees unused blocks.
    unsafe {
        if let Ok(heap) = GetProcessHeap() {
            HeapCompact(heap, HEAP_FLAGS(0));
        }
    }
}

/// This process's private bytes, the counter browser-mvp C1 measures (FLT-11).
pub fn process_private_bytes() -> u64 {
    use windows::Win32::System::ProcessStatus::{
        GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
    };
    use windows::Win32::System::Threading::GetCurrentProcess;
    let mut counters = PROCESS_MEMORY_COUNTERS_EX {
        cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
        ..Default::default()
    };
    // SAFETY: the pseudo-handle of this process, and a counters struct of the size given.
    let read = unsafe {
        GetProcessMemoryInfo(
            GetCurrentProcess(),
            (&raw mut counters).cast::<PROCESS_MEMORY_COUNTERS>(),
            counters.cb,
        )
    };
    match read {
        Ok(()) => counters.PrivateUsage as u64,
        Err(e) => {
            tracing::warn!("could not read the process memory: {e}");
            0
        }
    }
}

impl Shell for Win32Shell {
    fn set_tabs(&mut self, tabs: &[TabView], active: usize) {
        let hwnd = self.controls.tabs;
        // SAFETY: each TCITEMW points at a NUL-terminated buffer that lives across the call.
        unsafe {
            SendMessageW(hwnd, TCM_DELETEALLITEMS, None, None);
            for (index, tab) in tabs.iter().enumerate() {
                let mut text: Vec<u16> = strip_label(tab).encode_utf16().chain(Some(0)).collect();
                let item = TCITEMW {
                    mask: TCIF_TEXT,
                    pszText: PWSTR(text.as_mut_ptr()),
                    ..Default::default()
                };
                let item_ptr = LPARAM(&item as *const _ as isize);
                SendMessageW(hwnd, TCM_INSERTITEMW, Some(WPARAM(index)), Some(item_ptr));
            }
            SendMessageW(hwnd, TCM_SETCURSEL, Some(WPARAM(active)), None);
        }
        KEPT_AWAKE.set(tabs.iter().map(|t| t.kept_awake).collect());
    }

    fn set_address(&mut self, text: &str) {
        WRITING_ADDRESS.set(true);
        // SAFETY: the HSTRING outlives the call.
        unsafe {
            let _ = SetWindowTextW(self.controls.address, &HSTRING::from(text));
        }
        WRITING_ADDRESS.set(false);
    }

    fn focus_address(&mut self, select_all: bool) {
        // Only move focus when Rusty is already the foreground app; focusing a control
        // while another app (e.g. a game) is foreground must not steal focus.
        // SAFETY: plain read of the foreground window.
        let foreground = unsafe { GetForegroundWindow() };
        let ours = foreground == self.controls.main
            // SAFETY: plain read of the child relationship for live windows.
            || unsafe { IsChild(self.controls.main, foreground).as_bool() };
        if !ours {
            return;
        }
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

    fn set_nav(&mut self, can_back: bool, can_fwd: bool, loading: bool) {
        // SAFETY: enabling and relabelling our own buttons.
        unsafe {
            let _ = EnableWindow(self.controls.back, can_back);
            let _ = EnableWindow(self.controls.forward, can_fwd);
            let glyph = if loading { STOP_GLYPH } else { RELOAD_GLYPH };
            let _ = SetWindowTextW(self.controls.reload, &HSTRING::from(glyph));
        }
    }

    fn set_star(&mut self, bookmarked: bool) {
        let glyph = if bookmarked { STAR_FILLED } else { STAR_EMPTY };
        // SAFETY: relabelling our own button; the HSTRING outlives the call.
        unsafe {
            let _ = SetWindowTextW(self.controls.star, &HSTRING::from(glyph));
        }
    }

    fn set_shield(&mut self, blocking: Option<bool>) {
        self.shield_glyph = if blocking == Some(false) {
            SHIELD_OFF
        } else {
            SHIELD_ON
        };
        self.label_shield();
        // SAFETY: enabling our own button.
        unsafe {
            let _ = EnableWindow(self.controls.shield, blocking.is_some());
        }
    }

    fn set_shield_count(&mut self, count: Option<u32>) {
        if self.shield_count != count {
            self.shield_count = count;
            self.label_shield();
        }
    }

    fn set_shield_tip(&mut self, tip: Option<&str>) {
        let mut text: Vec<u16> = tip.unwrap_or("").encode_utf16().chain([0]).collect();
        let tool = shield_tool(
            self.controls.main,
            RECT::default(),
            PWSTR(text.as_mut_ptr()),
        );
        // SAFETY: the tool struct and its text buffer outlive this synchronous call.
        unsafe {
            SendMessageW(
                self.controls.shield_tip,
                TTM_UPDATETIPTEXTW,
                None,
                Some(LPARAM(&raw const tool as isize)),
            );
        }
    }

    fn idle_ms(&self) -> u64 {
        // SAFETY: plain reads of the foreground window, the tick counter and the last input
        // time into a correctly sized struct.
        unsafe {
            let now = GetTickCount64();
            let foreground = GetForegroundWindow();
            if foreground == self.controls.main || IsChild(self.controls.main, foreground).as_bool()
            {
                let mut info = LASTINPUTINFO {
                    cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
                    dwTime: 0,
                };
                if GetLastInputInfo(&mut info).as_bool() {
                    // dwTime is the low 32 bits of the tick count.
                    return u64::from((now as u32).wrapping_sub(info.dwTime));
                }
                return 0;
            }
            now.saturating_sub(LEFT_AT.load(Ordering::Relaxed))
        }
    }

    fn wake_in(&mut self, ms: u32) {
        // SAFETY: (re)arming a timer on our own live window.
        unsafe {
            SetTimer(Some(self.controls.main), WAKE_TIMER, ms, None);
        }
    }

    fn confirm(&mut self, text: &str) -> bool {
        // SAFETY: a modal message box owned by our window; the HSTRING outlives the call.
        unsafe {
            MessageBoxW(
                Some(self.controls.main),
                &HSTRING::from(text),
                w!("Rusty Browser"),
                MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2,
            ) == IDYES
        }
    }

    fn show_menu(&mut self, at: MenuAt, items: &[MenuItem]) -> Option<usize> {
        let button = match at {
            MenuAt::Extensions => self.controls.extensions,
            MenuAt::Pages => self.controls.pages,
        };
        let mut rect = RECT::default();
        // SAFETY: the menu is created, shown modally and destroyed here; the strings outlive the
        // calls. Messages that arrive meanwhile are queued, not handled, so the controller is not
        // re-entered (design R5).
        unsafe {
            let _ = GetWindowRect(button, &mut rect);
            let menu = CreatePopupMenu().ok()?;
            for (i, item) in items.iter().enumerate() {
                let flags = if item.enabled {
                    MF_STRING
                } else {
                    MF_STRING | MF_GRAYED
                };
                let _ = AppendMenuW(menu, flags, i + 1, &HSTRING::from(item.text.as_str()));
            }
            let flags = TPM_RETURNCMD | TPM_RIGHTALIGN | TPM_TOPALIGN;
            let owner = self.controls.main;
            let choice = TrackPopupMenu(menu, flags, rect.right, rect.bottom, None, owner, None).0;
            let _ = DestroyMenu(menu);
            usize::try_from(choice).ok()?.checked_sub(1)
        }
    }

    fn private_bytes(&self) -> u64 {
        process_private_bytes()
    }

    fn set_status(&mut self, text: &str) {
        let status = self.controls.status;
        // SAFETY: setting text on and showing our own status bar; the HSTRING outlives the call.
        unsafe {
            let text = HSTRING::from(text);
            SendMessageW(
                status,
                SB_SETTEXTW,
                Some(WPARAM(0)),
                Some(LPARAM(text.as_ptr() as isize)),
            );
            let show = !text.is_empty();
            if IsWindowVisible(status).as_bool() != show {
                let _ = ShowWindow(status, if show { SW_SHOWNA } else { SW_HIDE });
                queue(Msg::Resized);
            }
        }
    }

    fn close_window(&mut self) {
        // SAFETY: asks our own window to close once the current message is done.
        unsafe {
            let _ = PostMessageW(Some(self.controls.main), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn flt_11_private_bytes_reads_this_process_and_follows_its_allocations() {
        let before = super::process_private_bytes();
        assert!(before > 1024 * 1024, "{before}");
        let block = vec![1u8; 64 * 1024 * 1024];
        let after = super::process_private_bytes();
        assert!(
            after >= before + 48 * 1024 * 1024,
            "{before} -> {after} with {} bytes held",
            block.len()
        );
        drop(block);
    }
}
