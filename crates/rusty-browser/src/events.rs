//! The queue between callbacks (window procedure, web view handlers) and the controller.
//!
//! Callbacks never touch the controller. They push a [`Msg`] and post [`WM_APP_WAKE`]; the loop
//! drains the queue when nothing else holds the application state (design: thread model).

use std::sync::mpsc::Sender;

use browser_core::AppEvent;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

/// Posted to the main window when the queue has something to drain.
pub const WM_APP_WAKE: u32 = WM_APP + 1;

/// One queued input.
#[derive(Debug)]
pub enum Msg {
    /// An input for the browser controller.
    Core(AppEvent),
    /// The main window's client area changed size or DPI.
    Resized,
    /// One hop of an ad click came back from its thread (NOISE-05).
    Click(crate::clicker::ClickStep),
}

/// A cloneable handle that queues a message and wakes the loop.
#[derive(Debug, Clone)]
pub struct EventSink {
    tx: Sender<Msg>,
    hwnd: isize,
}

impl EventSink {
    pub fn new(tx: Sender<Msg>, hwnd: HWND) -> Self {
        Self {
            tx,
            hwnd: hwnd.0 as isize,
        }
    }

    pub fn send(&self, msg: Msg) {
        if self.tx.send(msg).is_err() {
            return;
        }
        // SAFETY: posting a message to a window handle is sound even if the window is gone;
        // the call then fails and the message is dropped with the queue.
        unsafe {
            let _ = PostMessageW(
                Some(HWND(self.hwnd as _)),
                WM_APP_WAKE,
                WPARAM(0),
                LPARAM(0),
            );
        }
    }

    pub fn core(&self, event: AppEvent) {
        self.send(Msg::Core(event));
    }
}
