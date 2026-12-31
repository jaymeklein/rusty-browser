//! Ad noise: the vault of ads Rusty hid, and the rules for collecting them (NOISE-01..03).
//! Everything here is pure; the shell only carries the I/O.

use std::collections::BTreeMap;
use std::net::IpAddr;

use serde::{Deserialize, Serialize};

const DAY_MS: i64 = 24 * 60 * 60 * 1000;
/// "Only when idle" waits for this long without input (NOISE-14).
pub const IDLE_MS: u64 = 2 * 60 * 1000;

/// The most ads the vault keeps (NOISE-03).
pub const MAX_ADS: usize = 1_000;
/// An ad seen again on the same page within this time is not recorded again (NOISE-02).
pub const REPEAT_MS: i64 = 24 * 60 * 60 * 1000;
/// The longest ad text kept (NOISE-01).
pub const TEXT_MAX: usize = 200;
/// The file the companion's worker reads to reach the shell (design: Companion).
pub const CHANNEL_FILE: &str = "noise.json";

/// Most attempts at one click (NOISE-18).
pub const MAX_ATTEMPTS: u8 = 3;
/// Most redirects one click follows (NOISE-05).
pub const MAX_HOPS: u8 = 10;

/// What the user set for ad noise (NOISE-17). Missing fields take these defaults, so a
/// settings file from before ad noise loads with it on (design R3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NoiseSettings {
    pub click: bool,
    pub interval_secs: u32,
    pub share_percent: u8,
    pub never_click: Vec<String>,
    pub revisit: bool,
    /// Days before a site is revisited. Renamed from `revisit_days`, whose stored 7 was the
    /// old default and never the user's choice: the old key is ignored, so Q27's 1 applies to
    /// existing profiles (design R4).
    pub revisit_every_days: u32,
    pub revisit_secs: u32,
    /// Which page of a site is revisited (NOISE-13, Q29).
    pub revisit_page: RevisitPick,
    pub idle_only: bool,
}

/// Which page of a site a revisit loads (NOISE-13, Q29).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RevisitPick {
    /// The site's most recently visited page.
    #[default]
    Latest,
    /// The most recent page with no `?` in its address, else the site's home page.
    LatestNoQuery,
    /// `https://<host>/`.
    Home,
}

impl Default for NoiseSettings {
    fn default() -> Self {
        Self {
            click: true,
            interval_secs: 30,
            share_percent: 100,
            never_click: Vec::new(),
            revisit: true,
            revisit_every_days: 1,
            revisit_secs: 60,
            revisit_page: RevisitPick::Latest,
            idle_only: false,
        }
    }
}

/// The ranges of NOISE-17: (min, max).
pub const INTERVAL_RANGE: (u32, u32) = (5, 3600);
pub const SHARE_RANGE: (u32, u32) = (0, 100);
pub const DAYS_RANGE: (u32, u32) = (1, 365);
pub const REVISIT_SECS_RANGE: (u32, u32) = (10, 600);

fn within(v: u32, (lo, hi): (u32, u32)) -> bool {
    (lo..=hi).contains(&v)
}

impl NoiseSettings {
    /// Out-of-range values (a hand-edited file) take their defaults.
    pub fn sanitized(mut self) -> Self {
        let d = Self::default();
        if !within(self.interval_secs, INTERVAL_RANGE) {
            self.interval_secs = d.interval_secs;
        }
        if !within(u32::from(self.share_percent), SHARE_RANGE) {
            self.share_percent = d.share_percent;
        }
        if !within(self.revisit_every_days, DAYS_RANGE) {
            self.revisit_every_days = d.revisit_every_days;
        }
        if !within(self.revisit_secs, REVISIT_SECS_RANGE) {
            self.revisit_secs = d.revisit_secs;
        }
        self
    }

    /// Apply one change from the settings page (NOISE-17). `key` names the setting, `value` is
    /// what the user typed or ticked. A value outside its range is refused with
    /// "<setting> must be between <min> and <max>", and nothing changes.
    pub fn set(&mut self, key: &str, value: &str) -> Result<(), String> {
        let number = |name: &str, (lo, hi): (u32, u32)| -> Result<u32, String> {
            value
                .trim()
                .parse::<u32>()
                .ok()
                .filter(|v| (lo..=hi).contains(v))
                .ok_or_else(|| format!("{name} must be between {lo} and {hi}"))
        };
        let flag = || value == "true";
        match key {
            "click" => self.click = flag(),
            "interval" => self.interval_secs = number("Seconds between clicks", INTERVAL_RANGE)?,
            "share" => {
                self.share_percent = number("Share of ads clicked", SHARE_RANGE)? as u8;
            }
            "never" => {
                let mut sites: Vec<String> = Vec::new();
                for line in value.lines() {
                    let site = line.trim().trim_start_matches('.').to_ascii_lowercase();
                    if !site.is_empty() && !sites.contains(&site) {
                        sites.push(site);
                    }
                }
                self.never_click = sites;
            }
            "revisit" => self.revisit = flag(),
            "days" => self.revisit_every_days = number("Days before revisit", DAYS_RANGE)?,
            "revisitPage" => {
                self.revisit_page = match value {
                    "latest" => RevisitPick::Latest,
                    "latestNoQuery" => RevisitPick::LatestNoQuery,
                    "home" => RevisitPick::Home,
                    _ => return Err("Revisit page must be one of the listed choices".into()),
                }
            }
            "revisitSecs" => {
                self.revisit_secs = number("Seconds per revisit", REVISIT_SECS_RANGE)?;
            }
            "idle" => self.idle_only = flag(),
            _ => return Err(format!("Unknown setting {key}")),
        }
        Ok(())
    }

    /// `host` is a listed site or under one (NOISE-07).
    pub fn never(&self, host: &str) -> bool {
        self.never_click.iter().any(|s| {
            let s = s.trim().trim_start_matches('.').to_ascii_lowercase();
            !s.is_empty() && (host == s || host.ends_with(&format!(".{s}")))
        })
    }
}

/// Why a click did not complete.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClickError {
    /// The address, a redirect, or what a name resolves to is local (NOISE-08).
    Local,
    /// Clicking was switched off before the next request (NOISE-09).
    Stopped,
    /// No connection, a timeout, or an HTTP error (NOISE-18).
    Failed(String),
}

/// One ad as the companion reports it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Found {
    pub link: String,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub image: Option<String>,
    /// The address of the frame the link was read in, for a link from a subframe (NOISE-25).
    #[serde(default)]
    pub frame: Option<String>,
}

/// Where an ad stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum State {
    Waiting,
    NotSelected,
    Excluded,
    Clicked(i64),
    Failed,
    Skipped,
}

/// One recorded ad. Text fields only: no image or page content (N3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ad {
    pub id: u64,
    pub page: String,
    pub site: String,
    pub link: String,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub image: Option<String>,
    pub found_at: i64,
    pub state: State,
    #[serde(default)]
    pub attempts: u8,
    /// Where a clicked ad landed: the advertiser's host (NOISE-29).
    #[serde(default)]
    pub landing: Option<String>,
    /// The address of the frame the ad was found in, for an ad in a subframe; a revisit clicks
    /// at that frame (NOISE-28).
    #[serde(default)]
    pub frame: Option<String>,
}

/// The vault, saved as `vault.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Vault {
    next_id: u64,
    ads: Vec<Ad>,
    /// Each host revisited, with when its last revisit completed (NOISE-13). Read from the
    /// older `pages` key too, whose page addresses match no host and are pruned.
    #[serde(alias = "pages")]
    revisited: BTreeMap<String, i64>,
    /// The revisit list: each host a tab blocked an ad frame on, with its tries left
    /// (NOISE-26, NOISE-27).
    ad_sites: BTreeMap<String, u8>,
}

/// The revisits without an ad after which a site leaves the revisit list (NOISE-27, Q32).
pub const REVISIT_TRIES: u8 = 3;

/// Hosts that serve ad loaders: their tags, header bidding and ad widgets. A blocked script
/// from one counts as an ad frame, since a blocked loader never gets to make the frame
/// (NOISE-26, Q38). Analytics and trackers are not here.
const AD_LOADERS: &[&str] = &[
    "googletagservices.com",
    "securepubads.g.doubleclick.net",
    "googleads.g.doubleclick.net",
    "pagead2.googlesyndication.com",
    "tpc.googlesyndication.com",
    "adservice.google.com",
    "amazon-adsystem.com",
    "prebid.org",
    "adnxs.com",
    "rubiconproject.com",
    "pubmatic.com",
    "openx.net",
    "casalemedia.com",
    "indexww.com",
    "criteo.com",
    "criteo.net",
    "taboola.com",
    "outbrain.com",
    "media.net",
    "adsrvr.org",
    "triplelift.com",
    "sharethrough.com",
    "33across.com",
    "teads.tv",
    "yieldmo.com",
    "smartadserver.com",
    "adform.net",
    "moatads.com",
];

/// `s` with its `%XX` escapes decoded once; an escape that is not one stays as it is.
fn unescape(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |c: u8| (c as char).to_digit(16);
        if b[i] == b'%'
            && i + 2 < b.len()
            && let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2]))
        {
            out.push((h * 16 + l) as u8);
            i += 3;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Whether an ad network's click link only leads back to the page's own `site`: a house ad
/// the network filled an empty slot with, never an advertiser's (NOISE-01). The target is
/// the `adurl` parameter, escaped up to three times.
pub fn house_ad(link: &str, site: &str) -> bool {
    let mut s = link.to_owned();
    for _ in 0..4 {
        if let Some(at) = s.find("adurl=") {
            let target = &s[at + "adurl=".len()..];
            return !site.is_empty() && self::site(target) == site;
        }
        let next = unescape(&s);
        if next == s {
            break;
        }
        s = next;
    }
    false
}

/// Whether `url` is on a host that serves ad loaders (NOISE-26, Q38).
pub fn is_ad_loader(url: &str) -> bool {
    host_of(url).is_some_and(|host| {
        AD_LOADERS
            .iter()
            .any(|d| host == *d || host.ends_with(&format!(".{d}")))
    })
}

/// The host of a web address, lower case.
pub fn host_of(url: &str) -> Option<String> {
    let u = url::Url::parse(url).ok()?;
    if !matches!(u.scheme(), "http" | "https") {
        return None;
    }
    u.host_str().map(str::to_ascii_lowercase)
}

/// The page of one host to revisit (NOISE-13, Q29). `entries` are that host's web pages,
/// newest first.
pub fn revisit_page(entries: &[&str], pick: RevisitPick) -> Option<String> {
    let newest = *entries.first()?;
    let home = || {
        let mut u = url::Url::parse(newest).ok()?;
        u.set_path("/");
        u.set_query(None);
        u.set_fragment(None);
        Some(u.to_string())
    };
    match pick {
        RevisitPick::Latest => Some(newest.to_owned()),
        RevisitPick::LatestNoQuery => entries
            .iter()
            .find(|e| !e.contains('?'))
            .map(|e| (*e).to_owned())
            .or_else(home),
        RevisitPick::Home => home(),
    }
}

/// One site due, or coming due, for a revisit (NOISE-13, NOISE-21).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DueRevisit {
    pub host: String,
    pub page: String,
    pub due_at: i64,
}

fn web(url: &str) -> bool {
    url::Url::parse(url).is_ok_and(|u| matches!(u.scheme(), "http" | "https") && u.host().is_some())
}

/// The registrable domain of `url`'s host (`news.example.co.uk` -> `example.co.uk`).
pub fn site(url: &str) -> String {
    adblock::url_parser::parse_url(url)
        .map(|u| u.domain().to_owned())
        .unwrap_or_default()
}

fn clipped(text: Option<String>) -> Option<String> {
    let text = text?;
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.is_empty() {
        return None;
    }
    Some(text.chars().take(TEXT_MAX).collect())
}

impl Vault {
    pub fn ads(&self) -> &[Ad] {
        &self.ads
    }

    /// Each host with when its last revisit completed.
    pub fn revisits(&self) -> &BTreeMap<String, i64> {
        &self.revisited
    }

    /// The revisit list, each host with its tries left (NOISE-26).
    pub fn ad_sites(&self) -> &BTreeMap<String, u8> {
        &self.ad_sites
    }

    /// A tab blocked an ad frame on `host`: it is on the revisit list with all its tries
    /// (NOISE-26). Returns whether anything changed.
    pub fn ad_seen(&mut self, host: &str) -> bool {
        self.ad_sites.insert(host.to_owned(), REVISIT_TRIES) != Some(REVISIT_TRIES)
    }

    /// A revisit of `host` ran its full time (NOISE-27): `found` an ad gives the site all its
    /// tries back, none takes one away, and a site with none left leaves the list.
    pub fn revisit_done(&mut self, host: &str, found: bool) {
        let Some(tries) = self.ad_sites.get_mut(host) else {
            return;
        };
        if found {
            *tries = REVISIT_TRIES;
        } else {
            *tries = tries.saturating_sub(1);
            if *tries == 0 {
                self.ad_sites.remove(host);
            }
        }
    }

    /// Record the ads found on `page` (NOISE-01). Links and pages that are not http(s) are
    /// dropped, and so are links to the page's own site (Q17); the text is clipped to `TEXT_MAX`; the image address is kept only without text.
    /// Each ad is selected for clicking once, here: never on a listed site (NOISE-07), else when
    /// `roll()` is under the share (NOISE-06). Returns how many were recorded.
    pub fn record(
        &mut self,
        page: &str,
        found: Vec<Found>,
        now: i64,
        settings: &NoiseSettings,
        roll: &mut dyn FnMut() -> f64,
    ) -> usize {
        if !web(page) {
            return 0;
        }
        let site = site(page);
        let host = url::Url::parse(page)
            .ok()
            .and_then(|u| u.host_str().map(str::to_ascii_lowercase))
            .unwrap_or_default();
        let excluded = settings.never(&host);
        let mut added = 0;
        for f in found {
            if !web(&f.link) || self::site(&f.link) == site || house_ad(&f.link, &site) {
                continue;
            }
            // Once per page per day (NOISE-02).
            if self
                .ads
                .iter()
                .any(|a| a.page == page && a.link == f.link && now - a.found_at < REPEAT_MS)
            {
                continue;
            }
            // Room for one more: the oldest goes first (NOISE-03).
            while self.ads.len() >= MAX_ADS {
                self.drop_oldest();
            }
            let text = clipped(f.text);
            let image = if text.is_none() {
                f.image.filter(|i| web(i))
            } else {
                None
            };
            self.next_id += 1;
            self.ads.push(Ad {
                id: self.next_id,
                page: page.to_owned(),
                site: site.clone(),
                link: f.link,
                frame: f.frame,
                text,
                image,
                found_at: now,
                state: if excluded {
                    State::Excluded
                } else if roll() < f64::from(settings.share_percent) / 100.0 {
                    State::Waiting
                } else {
                    State::NotSelected
                },
                attempts: 0,
                landing: None,
            });
            added += 1;
        }
        added
    }

    /// Every site of `history` on the revisit list (NOISE-26) with its page to revisit and when
    /// it is due, soonest first (NOISE-13, NOISE-21). `history` is (url, last visit) of web pages; sites `skip` names
    /// are left out. A site never revisited is due at its last visit, so at once (Q39); after
    /// that, `days` after its last visit or revisit, whichever is later.
    pub fn due_revisits(
        &self,
        history: &[(&str, i64)],
        days: u32,
        pick: RevisitPick,
        skip: &dyn Fn(&str) -> bool,
    ) -> Vec<DueRevisit> {
        let mut by_host: BTreeMap<String, Vec<(&str, i64)>> = BTreeMap::new();
        for (url, at) in history {
            if let Some(host) = host_of(url) {
                by_host.entry(host).or_default().push((url, *at));
            }
        }
        let wait = i64::from(days) * DAY_MS;
        let mut due: Vec<DueRevisit> = by_host
            .into_iter()
            .filter(|(host, _)| self.ad_sites.contains_key(host) && !skip(host))
            .filter_map(|(host, mut pages)| {
                pages.sort_by_key(|(_, at)| std::cmp::Reverse(*at));
                let visit = pages[0].1;
                let due_at = match self.revisited.get(&host) {
                    Some(&revisit) => visit.max(revisit) + wait,
                    None => visit,
                };
                let urls: Vec<&str> = pages.iter().map(|(u, _)| *u).collect();
                let page = revisit_page(&urls, pick)?;
                Some(DueRevisit { host, page, due_at })
            })
            .collect();
        due.sort_by(|a, b| a.due_at.cmp(&b.due_at).then_with(|| a.host.cmp(&b.host)));
        due
    }

    /// A revisit of `host` completed, or its page was refused as local (NOISE-13); never
    /// called when one starts, so one cut short stays due (NOISE-15). Hosts no longer in
    /// `known` (history) are pruned.
    pub fn revisited(&mut self, host: &str, now: i64, known: &dyn Fn(&str) -> bool) {
        self.revisited.retain(|h, _| known(h));
        self.revisited.insert(host.to_owned(), now);
    }

    /// The ads waiting for their click, in the order they will be clicked (NOISE-21).
    pub fn waiting(&self) -> Vec<&Ad> {
        let mut waiting: Vec<&Ad> = self
            .ads
            .iter()
            .filter(|a| a.state == State::Waiting)
            .collect();
        // Stable: found order within the same number of attempts, as `next_click`.
        waiting.sort_by_key(|a| a.attempts);
        waiting
    }

    /// The oldest ad waiting for its click (NOISE-05).
    /// Ads keep the order they were found in; one that failed waits behind those with fewer
    /// attempts (NOISE-18), so retrying never reorders the vault (NOISE-03, NOISE-10).
    pub fn next_click(&self) -> Option<(u64, String)> {
        self.ads
            .iter()
            .filter(|a| a.state == State::Waiting)
            .min_by_key(|a| a.attempts)
            .map(|a| (a.id, a.link.clone()))
    }

    /// Mark a refused click as skipped without trying it (NOISE-08).
    pub fn skip(&mut self, id: u64) {
        if let Some(ad) = self.ads.iter_mut().find(|a| a.id == id) {
            ad.state = State::Skipped;
        }
    }

    /// Record how a click ended (NOISE-05, NOISE-08, NOISE-18). A stopped click stays waiting
    /// with no attempt counted. A failed one is tried again until `MAX_ATTEMPTS`; until then it
    /// goes behind the other waiting ads.
    pub fn clicked(&mut self, id: u64, result: Result<String, ClickError>, now: i64) {
        let Some(at) = self.ads.iter().position(|a| a.id == id) else {
            return;
        };
        let ad = &mut self.ads[at];
        match result {
            Ok(landing) => {
                ad.state = State::Clicked(now);
                ad.landing = Some(landing);
            }
            Err(ClickError::Local) => ad.state = State::Skipped,
            Err(ClickError::Stopped) => {}
            Err(ClickError::Failed(_)) => {
                ad.attempts += 1;
                if ad.attempts >= MAX_ATTEMPTS {
                    ad.state = State::Failed;
                }
            }
        }
    }

    /// Drop the oldest ad (NOISE-03).
    fn drop_oldest(&mut self) {
        if !self.ads.is_empty() {
            self.ads.remove(0);
        }
    }
}

/// Width and height of the network map (NOISE-11).
const TREE_W: usize = 64;
const TREE_H: usize = 14;
/// Longest bar of the site map.
const BAR_MAX: usize = 30;

impl Vault {
    /// Clicked ads as (site, network, unix ms), the network being the link's registrable
    /// domain (NOISE-11).
    fn clicks(&self) -> Vec<(String, String, i64)> {
        self.ads
            .iter()
            .filter_map(|a| match a.state {
                State::Clicked(at) => Some((a.site.clone(), site(&a.link), at)),
                _ => None,
            })
            .collect()
    }

    /// Ads clicked, and the sites they came from (NOISE-11).
    pub fn totals(&self) -> (usize, usize) {
        let clicks = self.clicks();
        let sites: std::collections::BTreeSet<&str> = clicks.iter().map(|c| c.0.as_str()).collect();
        (clicks.len(), sites.len())
    }

    /// The three ASCII maps of clicked ads (NOISE-11): (A) networks by share, (B) a 12-week
    /// calendar ending on `now`'s day (UTC), (C) each site's networks. Each starts with the totals.
    pub fn maps(&self, now: i64) -> [String; 3] {
        let clicks = self.clicks();
        let (clicked, sites) = self.totals();
        let head = format!(
            "{clicked} {} clicked on {sites} {}\n",
            if clicked == 1 { "ad" } else { "ads" },
            if sites == 1 { "site" } else { "sites" }
        );
        if clicks.is_empty() {
            let none = format!("{head}No ads clicked yet.\n");
            return [none.clone(), none.clone(), none];
        }
        [
            head.clone() + &network_map(&clicks),
            head.clone() + &calendar(&clicks, now),
            head + &site_map(&clicks),
        ]
    }

    /// Remove every collected ad; revisit dates stay (NOISE-12, Q30).
    pub fn clear(&mut self) {
        self.ads.clear();
    }
}

/// Counts per key, most first, then by name.
fn ranked<'a>(keys: impl Iterator<Item = &'a str>) -> Vec<(String, usize)> {
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for k in keys {
        *counts.entry(k).or_default() += 1;
    }
    let mut v: Vec<(String, usize)> = counts.into_iter().map(|(k, n)| (k.to_owned(), n)).collect();
    v.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    v
}

/// (A): one box per network, its area by its share of clicks; boxes share their borders.
fn network_map(clicks: &[(String, String, i64)]) -> String {
    let networks = ranked(clicks.iter().map(|c| c.1.as_str()));
    let mut grid = vec![vec![' '; TREE_W + 1]; TREE_H + 1];
    let mut boxes = Vec::new();
    split(&networks, (0, 0, TREE_W, TREE_H), &mut boxes);
    // Corners are '+'; where a border crosses another, it becomes '+' too.
    let mut put = |row: usize, col: usize, ch: char| {
        let cell: &mut char = &mut grid[row][col];
        *cell = match (*cell, ch) {
            (' ', c) => c,
            (old, c) if old == c => c,
            _ => '+',
        };
    };
    for &(x, y, w, h, _) in &boxes {
        for col in x + 1..x + w {
            put(y, col, '-');
            put(y + h, col, '-');
        }
        for row in y + 1..y + h {
            put(row, x, '|');
            put(row, x + w, '|');
        }
        for (row, col) in [(y, x), (y, x + w), (y + h, x), (y + h, x + w)] {
            put(row, col, '+');
        }
    }
    for &(x, y, w, h, i) in &boxes {
        let (name, n) = &networks[i];
        let label = format!("{name} {n}");
        // Labelled only when name and count fit inside the box.
        if h >= 2 && label.chars().count() < w {
            for (k, ch) in label.chars().enumerate() {
                grid[y + 1][x + 1 + k] = ch;
            }
        }
    }
    let mut out: String = grid
        .iter()
        .map(|r| r.iter().collect::<String>().trim_end().to_owned() + "\n")
        .collect();
    let hidden: Vec<String> = networks
        .iter()
        .enumerate()
        .filter(|(i, _)| !boxes.iter().any(|b| b.4 == *i && b.2 > 0))
        .map(|(_, (name, n))| format!("{name} {n}"))
        .collect();
    if !hidden.is_empty() {
        out += &format!("Too small to draw: {}\n", hidden.join(", "));
    }
    out
}

/// Lay `items` (indices into the ranked list, all of them) out in the rectangle, splitting the
/// longer side between two groups of near-equal clicks.
fn split(
    items: &[(String, usize)],
    rect: (usize, usize, usize, usize),
    out: &mut Vec<(usize, usize, usize, usize, usize)>,
) {
    fn go(
        items: &[(String, usize)],
        from: usize,
        to: usize,
        (x, y, w, h): (usize, usize, usize, usize),
        out: &mut Vec<(usize, usize, usize, usize, usize)>,
    ) {
        if from >= to {
            return;
        }
        let wide = w >= h * 2;
        let side = if wide { w } else { h };
        if to - from == 1 || side < 4 {
            // One network, or no room to split: the rest are too small to draw.
            out.push((x, y, w, h, from));
            return;
        }
        let total: usize = items[from..to].iter().map(|i| i.1).sum();
        let mut first = 0;
        let mut cut = from;
        while cut < to - 1 && (first + items[cut].1) * 2 <= total.max(1) {
            first += items[cut].1;
            cut += 1;
        }
        if cut == from {
            first = items[from].1;
            cut = from + 1;
        }
        let part = ((side as f64) * first as f64 / total as f64).round() as usize;
        let part = part.clamp(2, side - 2);
        if wide {
            go(items, from, cut, (x, y, part, h), out);
            go(items, cut, to, (x + part, y, w - part, h), out);
        } else {
            go(items, from, cut, (x, y, w, part), out);
            go(items, cut, to, (x, y + part, w, h - part), out);
        }
    }
    go(items, 0, items.len(), rect, out);
}

/// (B): the last 12 weeks, Monday to Sunday down, one column per week, the last being `now`'s.
fn calendar(clicks: &[(String, String, i64)], now: i64) -> String {
    let today = now.div_euclid(DAY_MS);
    // 1970-01-01 was a Thursday; Monday is 0.
    let weekday = (today + 3).rem_euclid(7);
    let start = today - weekday - 11 * 7;
    let mut days = [0usize; 12 * 7];
    for (_, _, at) in clicks {
        let d = at.div_euclid(DAY_MS);
        if (start..=today).contains(&d) {
            days[(d - start) as usize] += 1;
        }
    }
    let mark = |n: usize| match n {
        0 => ' ',
        1..=5 => '.',
        6..=20 => ':',
        21..=50 => '#',
        _ => '@',
    };
    let mut out = String::from("    12 weeks, oldest left\n");
    for (row, name) in ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"]
        .iter()
        .enumerate()
    {
        let cells: String = (0..12)
            .map(|week| {
                let i = week * 7 + row;
                let d = start + i as i64;
                if d > today { ' ' } else { mark(days[i]) }
            })
            .flat_map(|c| [c, ' '])
            .collect();
        out += &format!("{name} {}\n", cells.trim_end());
    }
    out + ". 1-5   : 6-20   # 21-50   @ 51+\n"
}

/// (C): each site, most clicked first, with one bar per network clicked from it.
fn site_map(clicks: &[(String, String, i64)]) -> String {
    let max = ranked(clicks.iter().map(|c| c.0.as_str()));
    let most = clicks.iter().map(|c| (c.0.as_str(), c.1.as_str())).fold(
        BTreeMap::<(&str, &str), usize>::new(),
        |mut m, k| {
            *m.entry(k).or_default() += 1;
            m
        },
    );
    let top = most.values().copied().max().unwrap_or(1);
    let mut out = String::new();
    for (site, _) in &max {
        out += &format!("{site}\n");
        let networks = ranked(clicks.iter().filter(|c| &c.0 == site).map(|c| c.1.as_str()));
        let width = networks
            .iter()
            .map(|n| n.0.chars().count())
            .max()
            .unwrap_or(0);
        for (network, n) in networks {
            let bar = (n * BAR_MAX).div_ceil(top).max(1);
            out += &format!("  {network:<width$} {} {n}\n", "#".repeat(bar));
        }
    }
    out
}

/// A hostname only a local network knows (NOISE-08).
pub fn local_host(host: &str) -> bool {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    const SUFFIXES: [&str; 10] = [
        "localhost",
        "local",
        "localdomain",
        "lan",
        "home",
        "internal",
        "intranet",
        "corp",
        "private",
        "home.arpa",
    ];
    if host.is_empty()
        || !host.contains('.') && host != "localhost" && host.parse::<IpAddr>().is_err()
    {
        // A single label resolves only through local search domains.
        return true;
    }
    SUFFIXES
        .iter()
        .any(|s| host == *s || host.ends_with(&format!(".{s}")))
}

/// An address a click must never reach: loopback, private, link-local, carrier-grade NAT,
/// multicast, unspecified, documentation, benchmarking or reserved (NOISE-08).
pub fn local_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let [a, b, ..] = v4.octets();
            v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_multicast()
                || v4.is_unspecified()
                || v4.is_broadcast()
                || v4.is_documentation()
                || a == 0
                || (a == 100 && (64..128).contains(&b))
                || (a == 198 && (b == 18 || b == 19))
                || a >= 240
                || (a == 192 && b == 0 && v4.octets()[2] == 0)
        }
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return local_ip(IpAddr::V4(v4));
            }
            let seg = v6.segments();
            let first = seg[0];
            // ::a.b.c.d (IPv4-compatible, deprecated) reaches IPv4 on some stacks.
            if seg[..6].iter().all(|&x| x == 0) && !v6.is_loopback() && !v6.is_unspecified() {
                return true;
            }
            v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || (first & 0xfe00) == 0xfc00
                || (first & 0xffc0) == 0xfe80
                || (first & 0xffc0) == 0xfec0
                || first == 0x2001 && v6.segments()[1] == 0x0db8
                || first == 0x0064 && v6.segments()[1] == 0xff9b
                // 6to4 (2002::/16) and Teredo (2001::/32) tunnel to an embedded IPv4 address.
                || first == 0x2002
                // IETF protocol assignments (2001::/23), Teredo included.
                || first == 0x2001 && seg[1] < 0x0200
                // Discard-only (100::/64).
                || first == 0x0100 && seg[1..4].iter().all(|&x| x == 0)
        }
    }
}

/// A link a click may request: http(s), a host that is not local-only, and not a literal
/// local address (NOISE-08). Checked on the ad's link and on every redirect (design R7).
pub fn click_url_ok(url: &str) -> bool {
    let Ok(u) = url::Url::parse(url) else {
        return false;
    };
    if !matches!(u.scheme(), "http" | "https") {
        return false;
    }
    match u.host() {
        Some(url::Host::Domain(d)) => !local_host(d),
        Some(url::Host::Ipv4(ip)) => !local_ip(IpAddr::V4(ip)),
        Some(url::Host::Ipv6(ip)) => !local_ip(IpAddr::V6(ip)),
        None => false,
    }
}

/// A cookie a click's response set, ready for the browser's cookie store.
#[derive(Debug, Clone, PartialEq)]
pub struct Cookie {
    pub name: String,
    pub value: String,
    /// `.example.com` for a domain cookie, `www.example.com` for a host-only one.
    pub domain: String,
    pub path: String,
    /// Unix seconds; `None` for a session cookie.
    pub expires: Option<f64>,
    pub secure: bool,
    pub http_only: bool,
    /// `strict`, `lax` or `none`, lower case; `None` when not given.
    pub same_site: Option<String>,
}

/// Parse one `Set-Cookie` header from a response to `request_url`, keeping it only when it is
/// for that host (RFC 6265 5.3): a `Domain` must be the host or a parent of it, and not a public
/// suffix (design R6). `now` is Unix seconds, for `Max-Age`.
pub fn parse_set_cookie(header: &str, request_url: &str, now: f64) -> Option<Cookie> {
    let url = url::Url::parse(request_url).ok()?;
    let host = url.host_str()?.to_ascii_lowercase();
    let mut parts = header.split(';');
    let (name, value) = parts.next()?.split_once('=')?;
    let name = name.trim();
    if name.is_empty() {
        return None;
    }
    let mut cookie = Cookie {
        name: name.to_owned(),
        value: value.trim().trim_matches('"').to_owned(),
        domain: host.clone(),
        path: default_path(url.path()),
        expires: None,
        secure: false,
        http_only: false,
        same_site: None,
    };
    let mut max_age = None;
    for attr in parts {
        let (key, val) = attr.split_once('=').unwrap_or((attr, ""));
        let val = val.trim();
        match key.trim().to_ascii_lowercase().as_str() {
            "domain" => {
                let d = val.trim_start_matches('.').to_ascii_lowercase();
                if d.is_empty() {
                    continue;
                }
                if !(host == d || host.ends_with(&format!(".{d}"))) {
                    return None;
                }
                if psl::suffix_str(&d) == Some(d.as_str()) && host != d {
                    return None;
                }
                cookie.domain = format!(".{d}");
            }
            "path" if val.starts_with('/') => cookie.path = val.to_owned(),
            "expires" => cookie.expires = http_date(val).or(cookie.expires),
            "max-age" => max_age = val.parse::<i64>().ok(),
            "secure" => cookie.secure = true,
            "httponly" => cookie.http_only = true,
            "samesite" => cookie.same_site = Some(val.to_ascii_lowercase()),
            _ => {}
        }
    }
    if let Some(age) = max_age {
        cookie.expires = Some(if age <= 0 { 0.0 } else { now + age as f64 });
    }
    if cookie.secure && url.scheme() != "https" {
        return None;
    }
    Some(cookie)
}

fn default_path(path: &str) -> String {
    match path.rfind('/') {
        Some(0) | None => "/".into(),
        Some(i) => path[..i].to_owned(),
    }
}

/// An HTTP date (`Wed, 21 Oct 2026 07:28:00 GMT`, also with dashes) as Unix seconds.
fn http_date(text: &str) -> Option<f64> {
    let text = text.replace('-', " ");
    let mut day = None;
    let mut month = None;
    let mut year = None;
    let mut time = None;
    for word in text.split_whitespace() {
        let w = word.trim_end_matches(',');
        if w.contains(':') {
            let t: Vec<i64> = w.split(':').filter_map(|p| p.parse().ok()).collect();
            if t.len() == 3 {
                time = Some(t[0] * 3600 + t[1] * 60 + t[2]);
            }
        } else if let Ok(n) = w.parse::<i64>() {
            if n > 31 || day.is_some() {
                year = Some(if n < 100 {
                    n + if n < 70 { 2000 } else { 1900 }
                } else {
                    n
                });
            } else {
                day = Some(n);
            }
        } else if let Some(m) = [
            "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
        ]
        .iter()
        .position(|m| w.to_ascii_lowercase().starts_with(m))
        {
            month = Some(m as i64 + 1);
        }
    }
    let (d, m, y, t) = (day?, month?, year?, time?);
    // Days from civil (Howard Hinnant's algorithm).
    let y2 = if m <= 2 { y - 1 } else { y };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some((days * 86_400 + t) as f64)
}

/// The channel file's content: where the companion posts and the secret it sends (NOISE-04).
pub fn channel_json(port: u16, token: &str) -> String {
    serde_json::json!({ "port": port, "token": token }).to_string()
}

/// The channel file of the revisit environment's companion: its own secret, and `show`, so
/// its pages show their ads again once they are filled, to be clicked; nobody sees a revisit
/// (NOISE-28).
pub fn revisit_channel_json(port: u16, token: &str) -> String {
    serde_json::json!({ "port": port, "token": token, "show": true }).to_string()
}

#[cfg(test)]
mod tests {

    #[test]
    fn noise_01_a_house_ad_that_leads_back_to_the_page_site_is_not_an_ad() {
        let house = "https://adclick.g.doubleclick.net/pcs/click%253Fxai%253DAKA%2526sig%253DCg0%2526adurl%253Dhttps://genius.com/shows/verified/latest?utm_campaign=NewHouseAdBackfill";
        assert!(house_ad(house, "genius.com"));
        assert!(!house_ad(house, "news.example"));
        let paid = "https://adclick.g.doubleclick.net/pcs/click?xai=AKA&sig=Cg0&adurl=https://go.crowdstrike.com/x";
        assert!(!house_ad(paid, "accuweather.com"));
        assert!(!house_ad("https://ads.example/click?id=1", "news.example"));
        let mut v = Vault::default();
        let found = |link: &str| Found {
            link: link.into(),
            text: None,
            image: None,
            frame: None,
        };
        let n = v.record(
            "https://genius.com/song",
            vec![found(house), found(paid)],
            0,
            &NoiseSettings::default(),
            &mut || 0.0,
        );
        assert_eq!(n, 1);
        assert_eq!(v.ads()[0].link, paid);
    }

    #[test]
    fn noise_26_an_ad_loader_counts_and_analytics_or_a_lookalike_does_not() {
        for url in [
            "https://securepubads.g.doubleclick.net/tag/js/gpt.js",
            "https://www.googletagservices.com/tag/js/gpt.js",
            "https://pagead2.googlesyndication.com/pagead/js/adsbygoogle.js",
            "https://c.amazon-adsystem.com/aax2/apstag.js",
            "https://cdn.taboola.com/libtrc/site/loader.js",
        ] {
            assert!(is_ad_loader(url), "{url}");
        }
        for url in [
            "https://www.google-analytics.com/analytics.js",
            "https://www.googletagmanager.com/gtag/js",
            "https://stats.g.doubleclick.net/j/collect",
            "https://notcriteo.com/x.js",
            "https://www.accuweather.com/app.js",
        ] {
            assert!(!is_ad_loader(url), "{url}");
        }
    }
    use super::*;

    /// Record with the default settings: every ad selected.
    fn record(v: &mut Vault, page: &str, found: Vec<Found>, now: i64) -> usize {
        v.record(page, found, now, &NoiseSettings::default(), &mut || 0.0)
    }

    fn found(link: &str, text: Option<&str>, image: Option<&str>) -> Found {
        Found {
            link: link.into(),
            text: text.map(str::to_owned),
            image: image.map(str::to_owned),
            frame: None,
        }
    }

    #[test]
    fn noise_01_a_found_ad_is_recorded_with_page_site_link_text_and_time() {
        let mut v = Vault::default();
        let long = "x".repeat(500);
        let n = record(
            &mut v,
            "https://news.example.co.uk/a?b=1",
            vec![
                found(
                    "https://ads.example/click?id=1",
                    Some("  Buy   now \n cheap "),
                    None,
                ),
                found(
                    "https://ads.example/click?id=2",
                    None,
                    Some("https://img.example/a.png"),
                ),
                found(
                    "https://ads.example/click?id=3",
                    Some(&long),
                    Some("https://img.example/b.png"),
                ),
            ],
            1_000,
        );
        assert_eq!(n, 3);
        let ads = v.ads();
        assert_eq!(ads[0].page, "https://news.example.co.uk/a?b=1");
        assert_eq!(ads[0].site, "example.co.uk");
        assert_eq!(ads[0].link, "https://ads.example/click?id=1");
        assert_eq!(ads[0].text.as_deref(), Some("Buy now cheap"));
        assert_eq!(ads[0].image, None);
        assert_eq!(ads[0].found_at, 1_000);
        assert_eq!(ads[0].state, State::Waiting);
        assert_eq!(ads[1].text, None);
        assert_eq!(ads[1].image.as_deref(), Some("https://img.example/a.png"));
        assert_eq!(
            ads[2].text.as_ref().map(|t| t.chars().count()),
            Some(TEXT_MAX)
        );
        assert_eq!(ads[2].image, None, "text wins over the image");
    }

    #[test]
    fn noise_01_a_link_to_the_page_own_site_is_not_an_ad() {
        let mut v = Vault::default();
        let n = record(
            &mut v,
            "https://www.cnn.com/",
            vec![
                found("https://www.cnn.com/affiliates", Some("Affiliates"), None),
                found("https://edition.cnn.com/x", Some("same site"), None),
                found("https://ads.example/c?1", Some("ad"), None),
            ],
            1,
        );
        assert_eq!(n, 1);
        assert_eq!(v.ads()[0].link, "https://ads.example/c?1");
    }

    #[test]
    fn noise_01_links_and_pages_that_are_not_web_addresses_are_not_recorded() {
        let mut v = Vault::default();
        assert_eq!(
            record(
                &mut v,
                "https://news.example/",
                vec![
                    found("javascript:void(0)", Some("x"), None),
                    found("data:text/html,hi", None, None),
                    found(
                        "https://ads.example/",
                        None,
                        Some("data:image/png;base64,AAAA")
                    ),
                ],
                1,
            ),
            1
        );
        assert_eq!(v.ads()[0].image, None, "an inline image is not kept");
        assert_eq!(
            record(
                &mut v,
                "file:///C:/a.html",
                vec![found("https://ads.example/", None, None)],
                2
            ),
            0
        );
        assert_eq!(v.ads().len(), 1);
    }

    #[test]
    fn noise_08_local_hosts_and_addresses_are_refused() {
        for url in [
            "http://localhost/",
            "http://LOCALHOST./",
            "http://router/",
            "http://nas.lan/",
            "http://printer.local/",
            "http://x.home.arpa/",
            "http://x.internal/",
            "http://127.0.0.1/",
            "http://10.1.2.3/",
            "http://172.16.0.1/",
            "http://192.168.0.10/",
            "http://169.254.169.254/latest/meta-data",
            "http://100.64.0.1/",
            "http://0.0.0.0/",
            "http://224.0.0.1/",
            "http://255.255.255.255/",
            "http://[::1]/",
            "http://[fd00::1]/",
            "http://[fe80::1]/",
            "http://[::ffff:192.168.1.1]/",
            "http://[::127.0.0.1]/",
            "http://[::7f00:1]/",
            "http://[2002:7f00:1::1]/",
            "http://[2001:0:4136:e378::1]/",
            "http://[100::1]/",
            "ftp://ads.example/",
            "javascript:alert(1)",
            "file:///C:/Windows",
        ] {
            assert!(!click_url_ok(url), "{url}");
        }
        for url in [
            "https://ads.example/c?id=1",
            "http://8.8.8.8/",
            "https://[2606:4700::1111]/",
            "https://[2001:4860:4860::8888]/",
        ] {
            assert!(click_url_ok(url), "{url}");
        }
    }

    #[test]
    fn noise_05_set_cookie_is_kept_only_for_its_own_host() {
        let now = 1_000.0;
        let c = parse_set_cookie(
            "id=42; Domain=.ads.example; Path=/; Max-Age=60; Secure; HttpOnly; SameSite=None",
            "https://click.ads.example/c?x=1",
            now,
        )
        .expect("a parent domain");
        assert_eq!(
            (
                c.name.as_str(),
                c.value.as_str(),
                c.domain.as_str(),
                c.path.as_str()
            ),
            ("id", "42", ".ads.example", "/")
        );
        assert_eq!(c.expires, Some(1_060.0));
        assert!(c.secure && c.http_only);
        assert_eq!(c.same_site.as_deref(), Some("none"));
        let host_only = parse_set_cookie("s=1", "https://ads.example/a/b", now).expect("host-only");
        assert_eq!(
            (
                host_only.domain.as_str(),
                host_only.path.as_str(),
                host_only.expires
            ),
            ("ads.example", "/a", None)
        );
        let dated = parse_set_cookie(
            "d=1; Expires=Wed, 21 Oct 2026 07:28:00 GMT",
            "https://ads.example/",
            now,
        )
        .expect("dated");
        assert_eq!(dated.expires, Some(1_792_567_680.0));
        // Another site, a public suffix, or Secure over http: dropped.
        assert!(
            parse_set_cookie("x=1; Domain=evil.example", "https://ads.example/", now).is_none()
        );
        assert!(parse_set_cookie("x=1; Domain=com", "https://ads.com/", now).is_none());
        assert!(parse_set_cookie("x=1; Domain=co.uk", "https://ads.co.uk/", now).is_none());
        assert!(parse_set_cookie("x=1; Secure", "http://ads.example/", now).is_none());
        assert!(parse_set_cookie("=1", "https://ads.example/", now).is_none());
    }

    #[test]
    fn noise_17_a_setting_out_of_range_is_refused_and_the_old_value_kept() {
        let mut n = NoiseSettings::default();
        for (key, bad, message) in [
            (
                "interval",
                "4",
                "Seconds between clicks must be between 5 and 3600",
            ),
            (
                "interval",
                "3601",
                "Seconds between clicks must be between 5 and 3600",
            ),
            (
                "interval",
                "ten",
                "Seconds between clicks must be between 5 and 3600",
            ),
            (
                "share",
                "101",
                "Share of ads clicked must be between 0 and 100",
            ),
            ("days", "0", "Days before revisit must be between 1 and 365"),
            (
                "days",
                "366",
                "Days before revisit must be between 1 and 365",
            ),
            (
                "revisitSecs",
                "9",
                "Seconds per revisit must be between 10 and 600",
            ),
            (
                "revisitSecs",
                "601",
                "Seconds per revisit must be between 10 and 600",
            ),
        ] {
            assert_eq!(n.set(key, bad), Err(message.to_owned()), "{key}={bad}");
        }
        assert_eq!(n, NoiseSettings::default(), "nothing changed");
        for (key, good) in [
            ("click", "false"),
            ("interval", "5"),
            ("share", "0"),
            ("never", "News.example\n\n .shop.example \nnews.example"),
            ("revisit", "false"),
            ("days", "365"),
            ("revisitSecs", "600"),
            ("revisitPage", "latestNoQuery"),
            ("idle", "true"),
        ] {
            assert_eq!(n.set(key, good), Ok(()), "{key}={good}");
        }
        assert_eq!(
            n,
            NoiseSettings {
                click: false,
                interval_secs: 5,
                share_percent: 0,
                never_click: vec!["news.example".into(), "shop.example".into()],
                revisit: false,
                revisit_every_days: 365,
                revisit_secs: 600,
                revisit_page: RevisitPick::LatestNoQuery,
                idle_only: true,
            }
        );
    }

    #[test]
    fn noise_17_out_of_range_noise_settings_take_their_defaults() {
        let wild = NoiseSettings {
            interval_secs: 1,
            share_percent: 101,
            revisit_every_days: 0,
            revisit_secs: 9_999,
            ..NoiseSettings::default()
        }
        .sanitized();
        assert_eq!(wild, NoiseSettings::default());
        let old: crate::settings::Settings =
            serde_json::from_str(r#"{"suspend_minutes": 5}"#).expect("old file");
        assert_eq!(
            old.noise,
            NoiseSettings::default(),
            "a file from before ad noise has it on"
        );
    }

    /// A vault with `n` ads from `page` to `network`, clicked at `at`.
    fn clicked_ads(v: &mut Vault, page: &str, network: &str, n: usize, at: i64) {
        for i in 0..n {
            let link = format!("https://click.{network}/{page}/{at}/{i}");
            record(v, page, vec![found(&link, Some("ad"), None)], at);
            let id = v.ads().last().map(|a| a.id).expect("recorded");
            v.clicked(id, Ok("shop.example".into()), at);
        }
    }

    /// 2026-03-11, a Wednesday, noon UTC.
    const WED: i64 = 1_773_230_400_000;

    fn sample() -> Vault {
        let mut v = Vault::default();
        clicked_ads(&mut v, "https://news.example/a", "doubleclick.net", 30, WED);
        clicked_ads(
            &mut v,
            "https://news.example/b",
            "taboola.com",
            10,
            WED - DAY_MS,
        );
        clicked_ads(
            &mut v,
            "https://shop.example/",
            "doubleclick.net",
            6,
            WED - 8 * DAY_MS,
        );
        clicked_ads(
            &mut v,
            "https://shop.example/",
            "criteo.com",
            2,
            WED - 90 * DAY_MS,
        );
        // Not clicked: left out of every map.
        record(
            &mut v,
            "https://blog.example/",
            vec![found("https://ads.example/x", None, None)],
            WED,
        );
        v
    }

    #[test]
    fn noise_11_the_network_map_sizes_boxes_by_share_and_labels_those_that_fit() {
        let [a, _, _] = sample().maps(WED);
        println!("{a}");
        assert!(a.starts_with("48 ads clicked on 2 sites\n"), "totals");
        assert!(a.contains("doubleclick.net 36"));
        assert!(a.contains("taboola.com 10"));
        let width = |label: &str| {
            let line = a.lines().find(|l| l.contains(label)).expect("drawn");
            let at = line.find(label).expect("label");
            let left = line[..at].rfind('|').expect("left border");
            let right = at + line[at..].find('|').expect("right border");
            right - left
        };
        assert!(
            width("doubleclick.net") > width("taboola.com"),
            "bigger share, bigger box"
        );
        assert!(!a.contains("ads.example"), "only clicked ads");
    }

    #[test]
    fn noise_11_the_calendar_marks_12_weeks_of_days_by_clicks() {
        let [_, b, _] = sample().maps(WED);
        println!("{b}");
        let row = |day: &str| {
            b.lines()
                .find(|l| l.starts_with(day))
                .map(|l| l[4..].to_owned())
                .expect("row")
        };
        // The last column is this week: Wednesday 30 clicks, Tuesday 10.
        assert_eq!(row("Wed").chars().nth(22), Some('#'));
        assert_eq!(row("Tue").chars().nth(22), Some(':'));
        // Last week's Tuesday: 6 clicks.
        assert_eq!(row("Tue").chars().nth(20), Some(':'));
        // Days after today are blank, and 90 days ago is off the map.
        assert_eq!(row("Thu").chars().nth(22), None);
        let marks: usize = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"]
            .iter()
            .map(|d| row(d).chars().filter(|c| !c.is_whitespace()).count())
            .sum();
        assert_eq!(marks, 3, "three days with clicks in the 12 weeks");
        assert!(b.contains(". 1-5   : 6-20   # 21-50   @ 51+"));
        assert!(b.starts_with("48 ads clicked on 2 sites\n"));
    }

    #[test]
    fn noise_11_the_site_map_has_a_bar_per_network_with_its_count() {
        let [_, _, c] = sample().maps(WED);
        println!("{c}");
        let lines: Vec<&str> = c.lines().collect();
        assert_eq!(lines[0], "48 ads clicked on 2 sites");
        assert_eq!(lines[1], "news.example");
        assert!(
            lines[2].starts_with("  doubleclick.net #") && lines[2].ends_with(" 30"),
            "{}",
            lines[2]
        );
        assert!(
            lines[3].starts_with("  taboola.com     #") && lines[3].ends_with(" 10"),
            "{}",
            lines[3]
        );
        assert_eq!(lines[4], "shop.example");
        assert!(lines[5].ends_with(" 6") && lines[6].ends_with(" 2"));
        let bar = |l: &str| l.matches('#').count();
        assert_eq!(bar(lines[2]), 30);
        assert_eq!(bar(lines[3]), 10);
    }

    #[test]
    fn noise_11_with_nothing_clicked_each_map_says_so() {
        let maps = Vault::default().maps(WED);
        for m in maps {
            assert_eq!(m, "0 ads clicked on 0 sites\nNo ads clicked yet.\n");
        }
    }

    #[test]
    fn noise_12_clear_removes_every_ad_and_keeps_revisit_dates() {
        let mut v = sample();
        v.revisited("news.example", 5, &|_| true);
        v.clear();
        assert!(v.ads().is_empty());
        assert_eq!(v.revisits().get("news.example"), Some(&5), "dates kept");
    }

    const D: i64 = DAY_MS;

    #[test]
    fn noise_26_only_sites_on_the_revisit_list_are_due() {
        let mut v = Vault::default();
        let history = [("https://ads.example/", 0), ("https://plain.example/", 0)];
        assert!(
            v.due_revisits(&history, 1, RevisitPick::Latest, &|_| false)
                .is_empty()
        );
        assert!(v.ad_seen("ads.example"));
        assert!(!v.ad_seen("ads.example"), "already there with every try");
        let due = v.due_revisits(&history, 1, RevisitPick::Latest, &|_| false);
        assert_eq!(
            due.iter().map(|d| d.host.as_str()).collect::<Vec<_>>(),
            ["ads.example"]
        );
        assert_eq!(v.ad_sites()["ads.example"], REVISIT_TRIES);
    }

    #[test]
    fn noise_27_three_revisits_without_an_ad_take_a_site_off_until_a_tab_sees_one_again() {
        let mut v = Vault::default();
        v.ad_seen("news.example");
        v.revisit_done("news.example", false);
        v.revisit_done("news.example", false);
        assert_eq!(v.ad_sites()["news.example"], 1);
        v.revisit_done("news.example", true);
        assert_eq!(
            v.ad_sites()["news.example"],
            REVISIT_TRIES,
            "an ad gives every try back"
        );
        for _ in 0..REVISIT_TRIES {
            v.revisit_done("news.example", false);
        }
        assert!(v.ad_sites().is_empty(), "three without an ad: off the list");
        let history = [("https://news.example/", 0)];
        assert!(
            v.due_revisits(&history, 1, RevisitPick::Latest, &|_| false)
                .is_empty()
        );
        v.revisit_done("other.example", false);
        assert!(v.ad_sites().is_empty(), "a site not on the list is ignored");
        assert!(
            v.ad_seen("news.example"),
            "back with the next ad seen in a tab"
        );
        assert_eq!(v.ad_sites()["news.example"], REVISIT_TRIES);
        // An older vault has no list and reads with an empty one.
        let old: Vault = serde_json::from_str(r#"{"next_id":0,"ads":[],"revisited":{}}"#)
            .expect("an older vault");
        assert!(old.ad_sites().is_empty());
    }

    #[test]
    fn noise_13_each_site_in_history_is_due_days_after_its_last_visit_or_revisit() {
        let mut v = Vault::default();
        for host in ["a.example", "b.example", "c.example"] {
            v.ad_seen(host);
            v.revisited(host, 0, &|_| true);
        }
        let history = [
            ("https://a.example/x", 10 * D),
            ("https://a.example/y", 12 * D),
            ("https://b.example/", 11 * D),
            ("http://c.example/", 20 * D),
            ("rusty://vault", 1),
            ("not a url", 1),
        ];
        let due = v.due_revisits(&history, 1, RevisitPick::Latest, &|_| false);
        let got: Vec<(&str, &str, i64)> = due
            .iter()
            .map(|d| (d.host.as_str(), d.page.as_str(), d.due_at))
            .collect();
        assert_eq!(
            got,
            [
                ("b.example", "https://b.example/", 12 * D),
                ("a.example", "https://a.example/y", 13 * D),
                ("c.example", "http://c.example/", 21 * D),
            ],
            "one per host, its latest page, soonest first"
        );
        // A completed revisit moves that site's date; old page-keyed entries are pruned.
        v.revisited("b.example", 15 * D, &|h| h != "https://old.example/");
        let due = v.due_revisits(&history, 7, RevisitPick::Latest, &|_| false);
        assert_eq!(due[0].host, "a.example");
        assert_eq!(due[0].due_at, 19 * D);
        assert_eq!(due[1].due_at, 22 * D, "b: revisit at 15 + 7");
        // Skipped sites are left out.
        let due = v.due_revisits(&history, 1, RevisitPick::Latest, &|h| h == "a.example");
        assert!(due.iter().all(|d| d.host != "a.example"));
    }

    #[test]
    fn noise_13_a_site_never_revisited_is_due_at_once_then_days_after() {
        let mut v = Vault::default();
        v.ad_seen("news.example");
        let history = [("https://news.example/story", 40 * D)];
        let due = v.due_revisits(&history, 7, RevisitPick::Latest, &|_| false);
        assert_eq!(
            due[0].due_at,
            40 * D,
            "the first revisit is due at the visit"
        );
        v.revisited("news.example", 40 * D + 60_000, &|_| true);
        let due = v.due_revisits(&history, 7, RevisitPick::Latest, &|_| false);
        assert_eq!(due[0].due_at, 47 * D + 60_000, "then 7 days after it");
    }

    #[test]
    fn noise_13_the_revisit_page_setting_picks_latest_no_query_or_home() {
        let newest_first = [
            "https://a.example/logout?token=1",
            "https://a.example/news/1",
            "https://a.example/",
        ];
        assert_eq!(
            revisit_page(&newest_first, RevisitPick::Latest).as_deref(),
            Some("https://a.example/logout?token=1")
        );
        assert_eq!(
            revisit_page(&newest_first, RevisitPick::LatestNoQuery).as_deref(),
            Some("https://a.example/news/1")
        );
        assert_eq!(
            revisit_page(&["https://a.example/p?q=1#f"], RevisitPick::LatestNoQuery).as_deref(),
            Some("https://a.example/"),
            "none without a query: the home page"
        );
        assert_eq!(
            revisit_page(&newest_first, RevisitPick::Home).as_deref(),
            Some("https://a.example/")
        );
        assert_eq!(revisit_page(&[], RevisitPick::Latest), None);
    }

    #[test]
    fn noise_17_an_old_revisit_days_value_is_ignored_and_one_day_applies() {
        let old: NoiseSettings =
            serde_json::from_str(r#"{"revisit_days": 7, "click": true}"#).expect("old");
        assert_eq!(old.revisit_every_days, 1);
        assert_eq!(old.revisit_page, RevisitPick::Latest);
        let v: Vault = serde_json::from_str(r#"{"ads": [], "pages": {"https://a.example/": 5}}"#)
            .expect("old vault");
        assert_eq!(v.revisits().len(), 1, "read, and pruned at the next stamp");
    }

    #[test]
    fn noise_21_waiting_ads_are_listed_in_click_order() {
        let mut v = Vault::default();
        for i in 0..3 {
            record(
                &mut v,
                "https://news.example/",
                vec![found(&format!("https://ads.example/{i}"), None, None)],
                i,
            );
        }
        let first = v.ads()[0].id;
        v.clicked(first, Err(ClickError::Failed("x".into())), 5);
        let second = v.ads()[1].id;
        v.clicked(second, Ok("shop.example".into()), 6);
        let order: Vec<&str> = v.waiting().iter().map(|a| a.link.as_str()).collect();
        assert_eq!(order, ["https://ads.example/2", "https://ads.example/0"]);
        assert_eq!(v.next_click().map(|n| n.1).as_deref(), Some(order[0]));
    }

    #[test]
    fn noise_02_the_same_ad_on_the_same_page_is_recorded_once_per_day() {
        let mut v = Vault::default();
        let ad = || vec![found("https://ads.example/c?1", Some("ad"), None)];
        assert_eq!(record(&mut v, "https://news.example/a", ad(), 0), 1);
        assert_eq!(
            record(&mut v, "https://news.example/a", ad(), REPEAT_MS - 1),
            0,
            "within a day"
        );
        assert_eq!(
            record(&mut v, "https://news.example/b", ad(), 10),
            1,
            "another page"
        );
        assert_eq!(
            record(
                &mut v,
                "https://news.example/a",
                vec![
                    found("https://ads.example/c?1", Some("ad"), None),
                    found("https://ads.example/c?1", Some("ad"), None)
                ],
                REPEAT_MS
            ),
            1,
            "a day later, once"
        );
        assert_eq!(v.ads().len(), 3);
    }

    #[test]
    fn noise_03_past_1000_ads_the_oldest_goes() {
        let mut v = Vault::default();
        record(
            &mut v,
            "https://old.example/",
            vec![found("https://ads.example/old", None, None)],
            0,
        );
        for i in 0..MAX_ADS - 1 {
            record(
                &mut v,
                "https://news.example/",
                vec![found(&format!("https://ads.example/{i}"), None, None)],
                1,
            );
        }
        assert_eq!(v.ads().len(), MAX_ADS);
        record(
            &mut v,
            "https://news.example/",
            vec![found("https://ads.example/new", None, None)],
            2,
        );
        assert_eq!(v.ads().len(), MAX_ADS);
        assert_eq!(v.ads()[0].link, "https://ads.example/0", "the oldest went");
        assert_eq!(
            v.ads().last().map(|a| a.link.as_str()),
            Some("https://ads.example/new")
        );
        assert!(v.ads().iter().all(|a| a.page != "https://old.example/"));
    }

    #[test]
    fn noise_01_the_vault_round_trips_as_text_only_json() {
        let mut v = Vault::default();
        record(
            &mut v,
            "https://news.example/",
            vec![found("https://ads.example/", Some("ad"), None)],
            5,
        );
        let json = serde_json::to_string(&v).expect("json");
        assert!(!json.contains("base64"));
        let back: Vault = serde_json::from_str(&json).expect("parse");
        assert_eq!(back, v);
        let old: Vault = serde_json::from_str("{}").expect("an empty file");
        assert!(old.ads().is_empty());
    }
}
