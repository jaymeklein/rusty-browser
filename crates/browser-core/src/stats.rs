//! The ad-block and ad-noise counters (NOISE-22, NOISE-24): requests blocked and ads clicked
//! today and since install, kept in `stats.json`.

use serde::{Deserialize, Serialize};

/// The counters kept across restarts.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Stats {
    /// The local calendar day the today counters count, as days since 1970-01-01.
    pub day: i64,
    pub blocked_today: u64,
    pub clicked_today: u64,
    pub blocked_all: u64,
    pub clicked_all: u64,
}

impl Stats {
    /// A new local day zeroes the today counters (NOISE-24 "since local midnight").
    fn roll_to(&mut self, day: i64) {
        if day != self.day {
            self.day = day;
            self.blocked_today = 0;
            self.clicked_today = 0;
        }
    }

    pub fn blocked(&mut self, day: i64, n: u64) {
        self.roll_to(day);
        self.blocked_today = self.blocked_today.saturating_add(n);
        self.blocked_all = self.blocked_all.saturating_add(n);
    }

    pub fn clicked(&mut self, day: i64) {
        self.roll_to(day);
        self.clicked_today = self.clicked_today.saturating_add(1);
        self.clicked_all = self.clicked_all.saturating_add(1);
    }

    /// The counters as they stand on `day`, without changing them.
    pub fn on(&self, day: i64) -> Stats {
        let mut s = self.clone();
        s.roll_to(day);
        s
    }
}

/// Days since 1970-01-01 in local time, for a Unix time and the local offset from UTC.
pub fn local_day(unix_ms: i64, offset_minutes: i64) -> i64 {
    (unix_ms + offset_minutes * 60_000).div_euclid(86_400_000)
}

/// The shield's count text: the number, or "99+" above 99 (NOISE-22).
pub fn badge(count: u32) -> String {
    if count > 99 {
        "99+".to_owned()
    } else {
        count.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn noise_24_a_new_local_day_zeroes_today_and_keeps_all_time() {
        let mut s = Stats::default();
        s.blocked(10, 5);
        s.clicked(10);
        s.blocked(10, 2);
        assert_eq!(
            (
                s.blocked_today,
                s.clicked_today,
                s.blocked_all,
                s.clicked_all
            ),
            (7, 1, 7, 1)
        );
        assert_eq!(s.on(11).blocked_today, 0, "read on the next day");
        assert_eq!(s.blocked_today, 7, "reading changes nothing");
        s.blocked(11, 1);
        assert_eq!(
            (
                s.blocked_today,
                s.clicked_today,
                s.blocked_all,
                s.clicked_all
            ),
            (1, 0, 8, 1)
        );
    }

    #[test]
    fn noise_24_the_local_day_turns_at_local_midnight() {
        // 2026-12-29 23:30 UTC is already 2026-12-30 in UTC+1, still 12-29 in UTC-3.
        let ms = 1_798_587_000_000;
        assert_eq!(local_day(ms, 0) + 1, local_day(ms, 60));
        assert_eq!(local_day(ms, 0), local_day(ms, -180));
    }

    #[test]
    fn noise_22_the_badge_shows_99_plus_above_99() {
        assert_eq!(badge(0), "0");
        assert_eq!(badge(99), "99");
        assert_eq!(badge(100), "99+");
    }
}
