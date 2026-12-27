//! When a hidden tab is suspended or discarded to give its memory back (MEM-03…MEM-06, MEM-10).

use std::time::{Duration, Instant};

use crate::tabs::{Tab, ViewState};

/// Default suspend time (MEM-03).
pub const DEFAULT_SUSPEND_MINUTES: u32 = 5;
/// Default discard time (MEM-04).
pub const DEFAULT_DISCARD_MINUTES: u32 = 15;

/// What the policy wants done to a tab now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemAction {
    Suspend,
    Discard,
}

/// The hidden times after which tabs are suspended and discarded. `None` turns a step off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MemoryPolicy {
    pub suspend_after: Option<Duration>,
    pub discard_after: Option<Duration>,
}

impl Default for MemoryPolicy {
    fn default() -> Self {
        Self::from_minutes(DEFAULT_SUSPEND_MINUTES, DEFAULT_DISCARD_MINUTES)
    }
}

impl MemoryPolicy {
    /// A policy from whole minutes, where 0 means never (MEM-09).
    pub fn from_minutes(suspend: u32, discard: u32) -> Self {
        let minutes = |m: u32| (m > 0).then(|| Duration::from_secs(u64::from(m) * 60));
        Self {
            suspend_after: minutes(suspend),
            discard_after: minutes(discard),
        }
    }

    /// The step due for `tab` at `now`, if any. Only hidden tabs that play no audio and are not
    /// kept awake are touched; a discard that is due wins over a suspend.
    pub fn decide(&self, tab: &Tab, now: Instant) -> Option<MemAction> {
        if tab.keep_awake || tab.playing_audio {
            return None;
        }
        let hidden_for = now.saturating_duration_since(tab.hidden_since?);
        let due = |after: Option<Duration>| after.is_some_and(|a| hidden_for >= a);
        match tab.state {
            ViewState::Discarded => None,
            _ if due(self.discard_after) => Some(MemAction::Discard),
            ViewState::Live if due(self.suspend_after) => Some(MemAction::Suspend),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ports::ViewId;
    use crate::tabs::TabId;

    const MIN: Duration = Duration::from_secs(60);

    fn hidden_tab(at: Instant) -> Tab {
        let mut tab = Tab::new(TabId(1), Some(ViewId(1)), "https://example.com/");
        tab.hidden_since = Some(at);
        tab
    }

    #[test]
    fn mem_03_suspends_a_tab_hidden_for_the_suspend_time() {
        let t0 = Instant::now();
        let policy = MemoryPolicy::default();
        let tab = hidden_tab(t0);
        assert_eq!(
            policy.decide(&tab, t0 + 5 * MIN - Duration::from_secs(1)),
            None
        );
        assert_eq!(policy.decide(&tab, t0 + 5 * MIN), Some(MemAction::Suspend));
    }

    #[test]
    fn mem_03_leaves_visible_and_already_suspended_tabs_alone_before_the_discard_time() {
        let t0 = Instant::now();
        let policy = MemoryPolicy::default();
        let mut tab = hidden_tab(t0);
        tab.hidden_since = None;
        assert_eq!(policy.decide(&tab, t0 + 60 * MIN), None);
        let mut tab = hidden_tab(t0);
        tab.state = ViewState::Suspended;
        assert_eq!(policy.decide(&tab, t0 + 10 * MIN), None);
    }

    #[test]
    fn mem_04_discards_a_tab_hidden_for_the_discard_time() {
        let t0 = Instant::now();
        let policy = MemoryPolicy::default();
        let mut tab = hidden_tab(t0);
        tab.state = ViewState::Suspended;
        assert_eq!(policy.decide(&tab, t0 + 15 * MIN), Some(MemAction::Discard));
        let live = hidden_tab(t0);
        assert_eq!(
            policy.decide(&live, t0 + 15 * MIN),
            Some(MemAction::Discard)
        );
        tab.state = ViewState::Discarded;
        assert_eq!(policy.decide(&tab, t0 + 60 * MIN), None);
    }

    #[test]
    fn mem_06_never_touches_a_tab_playing_audio() {
        let t0 = Instant::now();
        let mut tab = hidden_tab(t0);
        tab.playing_audio = true;
        assert_eq!(MemoryPolicy::default().decide(&tab, t0 + 60 * MIN), None);
    }

    #[test]
    fn mem_10_never_touches_a_tab_kept_awake() {
        let t0 = Instant::now();
        let mut tab = hidden_tab(t0);
        tab.keep_awake = true;
        assert_eq!(MemoryPolicy::default().decide(&tab, t0 + 60 * MIN), None);
    }

    #[test]
    fn mem_09_zero_minutes_turns_a_step_off() {
        let t0 = Instant::now();
        let tab = hidden_tab(t0);
        let no_suspend = MemoryPolicy::from_minutes(0, 15);
        assert_eq!(no_suspend.decide(&tab, t0 + 10 * MIN), None);
        assert_eq!(
            no_suspend.decide(&tab, t0 + 15 * MIN),
            Some(MemAction::Discard)
        );
        let never = MemoryPolicy::from_minutes(0, 0);
        assert_eq!(never.decide(&tab, t0 + 24 * 60 * MIN), None);
    }
}
