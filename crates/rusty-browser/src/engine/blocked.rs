//! Blocked requests reported to the controller per view, gathered for 250 ms so a page with
//! hundreds of blocks costs a few events (NOISE-22; ad-noise design, blocked counts). A view's
//! pending count is flushed before its next navigation starts, so an old page's blocks never
//! count against the new one (R2).

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap};

use browser_core::{AppEvent, EngineEvent, ViewId};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{KillTimer, SetTimer};

use crate::events::EventSink;

/// How long blocks are gathered before they are reported.
const COALESCE_MS: u32 = 250;

/// A view's blocks waiting to be reported: by host, and how many were frames.
type Pending = (BTreeMap<String, u32>, u32);

thread_local! {
    static PENDING: RefCell<HashMap<ViewId, Pending>> =
        RefCell::new(HashMap::new());
    static SINK: RefCell<Option<EventSink>> = const { RefCell::new(None) };
    static TIMER: Cell<usize> = const { Cell::new(0) };
}

/// Count one blocked request of `view` to `url`'s host, and whether it was a frame (NOISE-26).
pub(super) fn note(sink: &EventSink, view: ViewId, url: &str, frame: bool) {
    let host = url::Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(str::to_owned))
        .unwrap_or_default();
    PENDING.with_borrow_mut(|p| {
        let (hosts, frames) = p.entry(view).or_default();
        *hosts.entry(host).or_insert(0) += 1;
        *frames += u32::from(frame);
    });
    SINK.with_borrow_mut(|s| {
        if s.is_none() {
            *s = Some(sink.clone());
        }
    });
    if TIMER.get() == 0 {
        // SAFETY: a thread timer with no window; the message loop on this thread dispatches
        // its WM_TIMER to `fire`.
        let id = unsafe { SetTimer(None, 0, COALESCE_MS, Some(fire)) };
        TIMER.set(id);
    }
}

/// Report `view`'s pending blocks now.
pub(super) fn flush(view: ViewId) {
    let counts = PENDING.with_borrow_mut(|p| p.remove(&view));
    if let Some(counts) = counts {
        send(view, counts);
    }
}

fn send(view: ViewId, (counts, frames): Pending) {
    SINK.with_borrow(|s| {
        if let Some(sink) = s {
            sink.core(AppEvent::Engine(
                view,
                EngineEvent::Blocked {
                    counts: counts.into_iter().collect(),
                    frames,
                },
            ));
        }
    });
}

unsafe extern "system" fn fire(_: HWND, _: u32, id: usize, _: u32) {
    // SAFETY: stopping the thread timer this callback belongs to.
    unsafe {
        let _ = KillTimer(None, id);
    }
    TIMER.set(0);
    let all = PENDING.with_borrow_mut(std::mem::take);
    for (view, counts) in all {
        send(view, counts);
    }
}
