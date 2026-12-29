# Ad Noise Specification

**Approved**: 2026-12-28 - user: "Approve the spec"

## Problem Statement

The AdNauseam extension that the `adnauseam` feature installs costs 265 MB that never shrinks: its persistent background page runs a full uBlock Origin engine next to Rusty's own blocker (a 2026-12-28 measurement on six pages: built-in blocker ~722 MB, with AdNauseam ~994 MB, Brave ~1,175 MB). The user asked to "reimplement it on our engine. Not all of it" (Q1). Rusty already hides ads (browser-mvp ADB, filter-lists FLT-17..21). This feature adds AdNauseam's other half in Rusty's own code: collect the ads Rusty hides, "click" them in the background with the user's cookies so tracker profiles fill with noise, revisit the pages they came from, and show what was clicked as ASCII maps. The AdNauseam extension is then no longer installed (Q5).

AdNauseam is GPLv3 and Rusty is MIT/Apache, so its behavior is rebuilt in Rusty's own code. None of its code is copied.

## Goals

- [ ] Collecting ads adds no process: it runs in the hidden companion extension's existing script and worker (filter-lists FLT-18), and clicks run in the shell's own code with no renderer.
- [ ] The shell process stays at or below 30 MB private bytes with one blank tab and a full vault (1,000 ads), the browser-mvp budget.
- [ ] On the six pages of `scripts/compare-with-brave.ps1`, the process tree's private memory with ad noise on stays within 5% of the built-in blocker without it.

## Out of Scope

| Item | Why |
| --- | --- |
| Do Not Track and Global Privacy Control: sending either signal, or sparing sites that honor them | Q3: "nah, we'll follow neither. Just block everything" |
| Ad images: storing or loading them | Q9: "Dont store images" |
| AdNauseam's malware blocklist, vault import and export, notifications, and its own settings | Q2: only the parts chosen are rebuilt |
| The AdNauseam extension | Q5: "Stop installing it, remove it (Recommended)" |

## Must never

| # | Must never | Criterion |
| --- | --- | --- |
| N1 | A click or a revisit reaches a loopback, private, link-local, carrier-grade NAT, multicast or reserved address, or a local-only hostname | NOISE-08 |
| N2 | A web page records, reads or deletes vault entries, or sees that ads are collected: no element, attribute, global, message or request it can observe | NOISE-01, NOISE-04 |
| N3 | The vault holds an image or page content: only the text fields NOISE-01 names | NOISE-01 |
| N4 | Rusty makes an ad click to anything but a recorded ad's link and its redirects, or makes any while clicking is off | NOISE-05, NOISE-09 |
| N5 | A revisit is seen or heard: no visible window, no tab, no sound | NOISE-13 |

## External behavior

| Behavior relied on | Verified by | Evidence |
| --- | --- | --- |
| The WebView2 cookie manager (`ICoreWebView2CookieManager`) returns the cookies a site set for a URL (`GetCookies`), and a cookie created in Rust with `CreateCookie` and `AddOrUpdateCookie` is sent by the engine on its next request to that site | sandbox | 2026-12-28 spike, hidden window, WebView2 159: a page's `Set-Cookie: adnet=7` read back as `adnet=7`; after adding `fromrust=9` from Rust, the next request carried `Cookie: adnet=7; fromrust=9` |
| A Manifest V3 extension's service worker with `<all_urls>` host permission can `fetch` an HTTP server the shell runs on `127.0.0.1`, and a content script's message carries a value read from the page | sandbox | 2026-12-28 spike: `POST /collect` arrived at the shell's loopback listener with body `{"ad":"http://ads.example/click?id=1"}` read from the page's link |
| `WebResourceRequested`, even with `COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_ALL`, does not see requests from an extension's service worker, so the worker cannot use a hooked URL as its channel | sandbox | 2026-12-28 spike: the worker's `fetch('https://rusty-adn.invalid/collect')` never reached the handler, while the loopback fetch arrived |
| Content scripts run in a hidden web view, so collecting works during a hidden revisit | sandbox | 2026-12-28 spike: the window was created with `with_visible(false)` and the content script's message arrived |
| `ICoreWebView2BrowserExtension::Remove` removes an extension and its data (`chrome.storage`) | sandbox | 2026-12-28 adnauseam spike: after `Remove`, then `AddBrowserExtension`, the stored value read back `probe=undefined` |

## Assumptions & Open Questions

| Assumption / decision | Chosen default | Rationale | Confirmed? |
| --- | --- | --- | --- |
| Clicking defaults | On, every collected ad, at most one click every 30 s; each is a setting | Q6 | y - Q6 |
| Revisit defaults | On, after 7 days, any time (not only when idle), each page kept open 60 s, one page at a time | Q12, Q13, Q14 | y - Q12, Q13, Q14 |
| A repeated ad | The same ad link on the same page is recorded and clicked at most once in 24 hours | Q15 | y - Q15 |
| "Ad network" on the maps | The registrable domain of the ad's link (e.g. `doubleclick.net`) | Q16 | y - Q16 |
| What AdNauseam had collected | Lost when its extension is removed; Rusty's vault starts empty | Q5's option said its collected ads and settings are lost | y - Q5 |

**Open questions:** none - all resolved or logged above.

## Answers

- Q1 Request (2026-12-28): "I see. About adNauseam, let's reimplement it on our engine. Not all of it. Their github is open, so you could read it and "skip" part of the logic: https://github.com/dhowe/AdNauseam" - Problem Statement, NOISE-01, NOISE-05
- Q2 Which parts: "Collect hidden ads, Click collected ads, Ad Vault page, "Respect do not track sites. But follow https://globalprivacycontrol.org/ instead. (before continuing, show me their difference next)"" - NOISE-01, NOISE-05, NOISE-10; the DNT/GPC part was answered by Q3
- Q3 After the DNT/GPC comparison: "nah, we'll follow neither. Just block everything" - Out of Scope (no DNT or GPC), NOISE-05 (every site is clicked unless listed in NOISE-07)
- Q4 How clicks are sent: "With your cookies (Recommended)" - NOISE-05
- Q5 The AdNauseam extension: "Stop installing it, remove it (Recommended)" - NOISE-16
- Q6 How much clicking: "On, every ad, 1 per 30. (all configurable)" - NOISE-05, NOISE-06, NOISE-17
- Q7 Settings: "Clicking on/off, Seconds between clicks, Share of ads clicked, Sites never clicked, "new feature: save the ads original page link. When this option is enabled, it keeps links stored and after X days (configured) the page is reopened and the ads clicking thing runs again. Generating more noise"" - NOISE-06, NOISE-07, NOISE-09, NOISE-13, NOISE-17
- Q8 Vault size: "Last 1,000 ads + Clear (Recommended)" - NOISE-03, NOISE-12
- Q9 Vault images: "Cool ascii map of "clicked" ads. Dont store images" - NOISE-01, NOISE-11, N3
- Q10 Which ASCII map: "all of them" - NOISE-11
- Q11 How a revisit runs: "Hidden (allow me to check if only idle or any time)" - NOISE-13, NOISE-14, N5
- Q12 Revisits by default: "On by default" - NOISE-13
- Q13 Idle default: "Any time" - NOISE-14
- Q14 Revisit length: "60s, configurable, one original link per 60s" - NOISE-13, NOISE-17
- Q15 Duplicates: "Once per page per day (Recommended)" - NOISE-02
- Q16 Network name: "The ad link's domain (Recommended)" - NOISE-11

## User Stories

### P1: Hidden ads are collected ⭐ MVP

**User Story**: As a user, I want every ad Rusty hides to be kept as a record, so it can be clicked into noise and shown in the vault.

**Why P1**: Q1, Q2.

**Acceptance Criteria**:

1. **NOISE-01** WHEN Rusty's hiding (site-specific or generic, filter-lists FLT-18, FLT-19) hides an element that is a link, sits inside one, or contains one, whose address is `http` or `https` THEN the system SHALL record one ad in the vault: the page's address, the page's site (registrable domain), the ad's link, the ad's text (at most 200 characters) or else its image's address, and the time found. No image or other page content is stored, and the page observes nothing: no element, attribute, global, message or request.
2. **NOISE-02** WHEN an ad with the same link was recorded for the same page less than 24 hours ago THEN the system SHALL not record it again.
3. **NOISE-03** WHEN recording an ad would put more than 1,000 ads in the vault THEN the system SHALL first drop the oldest ad.
4. **NOISE-04** WHEN a message claiming to be collected ads reaches the shell without the secret the shell gave the companion extension THEN the system SHALL ignore it.

**Independent Test**: Open a local page with an element the lists hide, holding a link: see one vault entry with the page, site, link and text; reload it: still one entry; post a forged ad to the shell without the secret: no entry.

### P1: Collected ads are clicked ⭐ MVP

**User Story**: As a user, I want collected ads clicked in the background with my cookies, so my tracking profile fills with noise.

**Why P1**: Q4, Q6.

**Acceptance Criteria**:

1. **NOISE-05** WHILE clicking is on, every N seconds (the "Seconds between clicks" setting, 30 by default) THEN the system SHALL take the oldest ad that is selected for clicking and not yet clicked, failed or skipped, and send one `GET` to its link from the shell. It follows up to 10 redirects, sends with each request the browser's cookies for that address (External behavior) and the browser's User-Agent, stores every cookie a response sets back into the browser, reads at most 256 KiB of the body, and marks the ad clicked with the time. Nothing is rendered or run.
2. **NOISE-06** WHEN an ad is recorded THEN the system SHALL select it for clicking with the probability set by "Share of ads clicked" (100% by default), decided once; an ad not selected stays in the vault as "not clicked".
3. **NOISE-07** WHEN an ad is recorded on a site in "Sites never clicked" (the site itself or any subdomain) THEN the system SHALL record it as "not clicked" and never click it.
4. **NOISE-08** WHEN a click's address, or a redirect's, is not `http` or `https`, names a local-only hostname (`localhost`, or one ending in `.local`, `.localdomain`, `.lan`, `.home`, `.internal`, `.intranet`, `.corp`, `.private` or `.home.arpa`), or resolves to a loopback, private, link-local, carrier-grade NAT, multicast or reserved IPv4 or IPv6 address THEN the system SHALL not send it and mark the ad "skipped: local address".
5. **NOISE-09** WHILE clicking is off THEN the system SHALL send no click; ads are still collected.
6. **NOISE-18** WHEN a click fails (no connection, a timeout after 20 s, or HTTP 400 or above) THEN the system SHALL try it again at a later turn, and after 3 failed attempts mark it "failed".

**Independent Test**: With a local ad server and the local-address guard pointed at a test resolver, record an ad: within one interval the server sees a GET carrying the browser's cookie for its site, and a cookie it sets is then in the browser; switch clicking off: no request.

### P1: The AdNauseam extension goes away ⭐ MVP

**User Story**: As a user, I want the 265 MB AdNauseam extension gone now that Rusty does this itself.

**Why P1**: Q5.

**Acceptance Criteria**:

1. **NOISE-16** WHEN the browser starts THEN the system SHALL not download or install AdNauseam (this retires the `adnauseam` feature's ADN-01..07). IF AdNauseam (ID `dkoaabhijcomjinndlgbmfnmnjnmdeeb`) is installed THEN the system SHALL remove it and its data, and Rusty's blocker, companion, shield and settings work as they do without it (no standby, no AdNauseam tooltip or note).

**Independent Test**: Start with AdNauseam in the profile: it is gone from the Extensions menu, the shield works, and an ad request is blocked by Rusty.

### P2: Pages with ads are revisited

**User Story**: As a user, I want the pages ads came from reopened later out of sight, so their new ads are collected and clicked too.

**Why P2**: Q7, Q11, Q12.

**Acceptance Criteria**:

1. **NOISE-13** WHILE revisits are on (the default) and a page in the vault was last loaded or revisited at least D days ago (the "Days before revisit" setting, 7 by default) THEN the system SHALL load that page in a hidden, muted web view with no tab, keep it open for S seconds (the "Seconds per revisit" setting, 60 by default), and then close it. One page at a time, oldest due first, starting no more than one page per S seconds. Ads found during the revisit are recorded and clicked like any others.
2. **NOISE-14** WHILE "Only when idle" is checked (unchecked by default) THEN the system SHALL start a revisit only after 2 minutes with no keyboard or mouse input in Rusty.
3. **NOISE-15** WHEN the browser closes during a revisit THEN the system SHALL drop it, and the page stays due for the next start.

**Independent Test**: With revisits due "now" on a local page, see the page requested again from a web view no tab shows, closed after the set seconds, and a new ad from it recorded.

### P2: The Ad Vault

**User Story**: As a user, I want to see what was collected and clicked, drawn as ASCII maps.

**Why P2**: Q2, Q9, Q10.

**Acceptance Criteria**:

1. **NOISE-10** WHEN the user chooses "Ad Vault" in the ☰ menu THEN the system SHALL open `rusty://vault`, listing the vault's ads newest first, each with its site, text or image address, link, time found, and its state: "clicked <time>", "waiting", "not clicked", "failed" or "skipped: local address".
2. **NOISE-11** WHEN `rusty://vault` opens THEN the system SHALL draw three ASCII maps of clicked ads, the network being the registrable domain of an ad's link: (A) one box per network, its area by its share of clicks, labelled with its name and count when they fit; (B) a 12-week calendar, one cell per day, marked by that day's clicks (`.` 1-5, `:` 6-20, `#` 21-50, `@` 51 or more, blank for none); (C) each site, with one bar per network clicked from it and the count. Each map shows the totals: ads clicked and sites.
3. **NOISE-12** WHEN the user presses "Clear vault" and confirms THEN the system SHALL empty the vault and its revisit list.

**Independent Test**: Seed the vault with clicked ads on known days and networks: see the list and the three maps with the expected boxes, cells and bars; clear it: the page shows an empty vault.

### P2: Settings

**User Story**: As a user, I want to change how much noise Rusty makes.

**Why P2**: Q6, Q7, Q11, Q14.

**Acceptance Criteria**:

1. **NOISE-17** WHEN the user opens `rusty://settings` THEN the system SHALL show an "Ad noise" section with: "Click ads" (on), "Seconds between clicks" (30; 5 to 3600), "Share of ads clicked" (100%; 0 to 100), "Sites never clicked" (empty; one site per line), "Revisit pages" (on), "Days before revisit" (7; 1 to 365), "Seconds per revisit" (60; 10 to 600) and "Only when idle" (off). A change applies at once and survives restarts; a value outside its range is refused with "<setting> must be between <min> and <max>" and the old value kept.

**Independent Test**: Change each setting, restart: each is kept; enter 2 seconds between clicks: the message shows and 30 stays.

## Edge Cases

- WHEN the vault file is missing or unreadable at start THEN the system SHALL start with an empty vault and log a warning (browser-mvp DATA-02).
- WHEN a site is paused with the shield THEN nothing is hidden there, so nothing is collected (filter-lists FLT-20).
- WHEN an ad's link is not `http(s)` (e.g. `javascript:`) THEN the system SHALL not record it.

## Requirement Traceability

| Requirement ID | Story | Status |
| --- | --- | --- |
| NOISE-01 | P1: Hidden ads are collected | Pending |
| NOISE-02 | P1: Hidden ads are collected | Pending |
| NOISE-03 | P1: Hidden ads are collected | Pending |
| NOISE-04 | P1: Hidden ads are collected | Pending |
| NOISE-05 | P1: Collected ads are clicked | Pending |
| NOISE-06 | P1: Collected ads are clicked | Pending |
| NOISE-07 | P1: Collected ads are clicked | Pending |
| NOISE-08 | P1: Collected ads are clicked | Pending |
| NOISE-09 | P1: Collected ads are clicked | Pending |
| NOISE-18 | P1: Collected ads are clicked | Pending |
| NOISE-16 | P1: The AdNauseam extension goes away | Pending |
| NOISE-13 | P2: Pages with ads are revisited | Pending |
| NOISE-14 | P2: Pages with ads are revisited | Pending |
| NOISE-15 | P2: Pages with ads are revisited | Pending |
| NOISE-10 | P2: The Ad Vault | Pending |
| NOISE-11 | P2: The Ad Vault | Pending |
| NOISE-12 | P2: The Ad Vault | Pending |
| NOISE-17 | P2: Settings | Pending |

## Success Criteria

- [ ] With ad noise on, a page whose ads Rusty hides produces vault entries and clicks, with no new process and nothing the page can observe.
- [ ] The memory Goals hold.
