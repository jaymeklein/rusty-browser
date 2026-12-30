# Ad Noise Specification

**Approved**: 2026-12-30 - user: "the first revisit should be almost instant." (amended for Q39: NOISE-13; earlier 2026-12-30 - user: "Approve and build" (amended for Q38: NOISE-26; earlier 2026-12-30 - user: "approve as written, as long as the clicks are working" (reopened for Q35-Q37: NOISE-05, NOISE-28, NOISE-29; earlier 2026-12-29 - user: "Approve spec and tasks" for Q32-Q34: NOISE-13, NOISE-26, NOISE-27; earlier 2026-12-29 - user: "yes, reopen it and keep going. I wanna see it working", amended for Q31: NOISE-25 and the 400 MB revisit limit; earlier approvals 2026-12-29 and 2026-12-28 - user: "Approve the spec")))

## Problem Statement

The AdNauseam extension that the `adnauseam` feature installs costs 265 MB that never shrinks: its persistent background page runs a full uBlock Origin engine next to Rusty's own blocker (a 2026-12-28 measurement on six pages: built-in blocker ~722 MB, with AdNauseam ~994 MB, Brave ~1,175 MB). The user asked to "reimplement it on our engine. Not all of it" (Q1). Rusty already hides ads (browser-mvp ADB, filter-lists FLT-17..21). This feature adds AdNauseam's other half in Rusty's own code: collect the ads Rusty hides, "click" them in the background with the user's cookies so tracker profiles fill with noise, revisit the pages they came from, and show what was clicked as ASCII maps. The AdNauseam extension is then no longer installed (Q5).

AdNauseam is GPLv3 and Rusty is MIT/Apache, so its behavior is rebuilt in Rusty's own code. None of its code is copied.

## Goals

- [ ] Collecting ads adds no process: it runs in the hidden companion extension's existing script and worker (filter-lists FLT-18), and clicks run in the shell's own code with no renderer.
- [ ] The shell process stays at or below 30 MB private bytes with one blank tab and a full vault (1,000 ads), the browser-mvp budget.
- [ ] On the six pages of `scripts/compare-with-brave.ps1`, the process tree's private memory with ad noise on stays within 5% of the built-in blocker without it while no revisit is open: tabs block everything as before (Q26).
- [ ] While a revisit or a click's view is open (one page, its ads loading hidden), the process tree grows by at most 400 MB (Q31, Q35), and returns to within 5% of before once it closes. The measured cost of ads loading hidden was about 155 MB per page (Q26).
- [ ] The shield widget costs nothing while closed: its page exists only while it is open.

## Out of Scope

| Item | Why |
| --- | --- |
| Do Not Track and Global Privacy Control: sending either signal, or sparing sites that honor them | Q3: "nah, we'll follow neither. Just block everything" |
| Ad images: storing or loading them | Q9: "Dont store images" |
| AdNauseam's malware blocklist, vault import and export, notifications, and its own settings | Q2: only the parts chosen are rebuilt |
| The AdNauseam extension | Q5: "Stop installing it, remove it (Recommended)" |
| Loading ads in the tabs the user browses | Q26: "Only in the background window (Recommended)" |
| An estimate of what the clicks cost advertisers | Q25: "Drop the cost estimate" |
| An icon drawn inside web pages | Q22: the widget opens from the toolbar shield, so pages see nothing |

## Must never

| # | Must never | Criterion |
| --- | --- | --- |
| N1 | A click or a revisit reaches a loopback, private, link-local, carrier-grade NAT, multicast or reserved address, or a local-only hostname | NOISE-08, NOISE-20 |
| N2 | A web page records, reads or deletes vault entries, or sees that ads are collected: no element, attribute, global, message or request it can observe | NOISE-01, NOISE-04 |
| N3 | The vault holds an image or page content: only the text fields NOISE-01 names | NOISE-01 |
| N4 | Rusty makes an ad click to anything but a recorded ad's link and its redirects, or makes any while clicking is off | NOISE-05, NOISE-09 |
| N5 | A revisit is seen or heard: no visible window, no tab, no sound | NOISE-13 |
| N6 | A tab the user browses loads an ad request the lists block, because of ad noise | NOISE-19 |

## External behavior

| Behavior relied on | Verified by | Evidence |
| --- | --- | --- |
| The WebView2 cookie manager (`ICoreWebView2CookieManager`) returns the cookies a site set for a URL (`GetCookies`), and a cookie created in Rust with `CreateCookie` and `AddOrUpdateCookie` is sent by the engine on its next request to that site | sandbox | 2026-12-28 spike, hidden window, WebView2 159: a page's `Set-Cookie: adnet=7` read back as `adnet=7`; after adding `fromrust=9` from Rust, the next request carried `Cookie: adnet=7; fromrust=9` |
| A Manifest V3 extension's service worker with `<all_urls>` host permission can `fetch` an HTTP server the shell runs on `127.0.0.1`, and a content script's message carries a value read from the page | sandbox | 2026-12-28 spike: `POST /collect` arrived at the shell's loopback listener with body `{"ad":"http://ads.example/click?id=1"}` read from the page's link |
| `WebResourceRequested`, even with `COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_ALL`, does not see requests from an extension's service worker, so the worker cannot use a hooked URL as its channel | sandbox | 2026-12-28 spike: the worker's `fetch('https://rusty-adn.invalid/collect')` never reached the handler, while the loopback fetch arrived |
| Content scripts run in a hidden web view, so collecting works during a hidden revisit | sandbox | 2026-12-28 spike: the window was created with `with_visible(false)` and the content script's message arrived |
| `WebResourceRequested` fires for every request of a view, including an iframe's document, its resources and each redirect target, and a request held with `GetDeferral` can be failed later on the UI thread (`SetUri` to the blocked address, then `Complete`) without the server seeing it | sandbox | 2026-12-29 spike, hidden window, WebView2 159, local server on 0.0.0.0: an image on 127.0.0.3, an iframe on 127.0.0.2 and a 302 target on 127.0.0.4 each fired the event, were held 300 ms and failed; the server saw only the page, `/redir` and the favicon |
| A WebSocket's upgrade request does not raise `WebResourceRequested`, yet reaches its server; a service worker's requests raise it with source kind `SERVICE_WORKER` in the handler of the view that registered it | sandbox | 2026-12-29 spike, WebView2 159: the server logged `/ws (upgrade)` with no handler event, and `/sw.js`, `/sw`, `/sw2` arrived in view A's handler with source 4; view B saw none. Chromium's local-network protection did not block a page marked public (`--ip-address-space-overrides`) from reaching 127.0.0.1 |
| Two WebView2 environments with different data folders and arguments run in one process; one started with `--proxy-server=http://127.0.0.1:<port> --proxy-bypass-list=<-loopback>` sends every request through the proxy, loopback and WebSockets (as `CONNECT`) included, while the other goes direct; `GetCookies("")` returns all of a profile's cookies and `AddOrUpdateCookie` writes them into the other profile, which then sends them | sandbox | 2026-12-29 spike: the proxy logged `GET /page`, refused `CONNECT 127.0.0.1:<p2>` (the WebSocket) and `/img`, `/fetch`; the target server saw nothing from environment B; B's `/echo` showed `adnet=7` copied from A |
| Cancelling `NavigationStarting` (a redirect) or `FrameNavigationStarting` (an iframe) does not stop the request: the server still receives it | sandbox | same spike: with both cancelled, the server saw `127.0.0.2/frame` and `127.0.0.4/target` |
| `ICoreWebView2BrowserExtension::Remove` removes an extension and its data (`chrome.storage`) | sandbox | 2026-12-28 adnauseam spike: after `Remove`, then `AddBrowserExtension`, the stored value read back `probe=undefined` |

## Assumptions & Open Questions

| Assumption / decision | Chosen default | Rationale | Confirmed? |
| --- | --- | --- | --- |
| Clicking defaults | On, every collected ad, at most one click every 30 s; each is a setting | Q6 | y - Q6 |
| Revisit defaults | On, each visited site at most once a day, any time (not only when idle), each page kept open 60 s, one page at a time | Q12, Q13, Q14, Q27 | y - Q12, Q13, Q14, Q27 |
| Which page of a site is revisited | The site's most recently visited page in history | Q27's option: "Each site you visited (its last page)" | y - Q27 |
| "Blocked" on the shield and widget | Requests the lists block in the user's tabs (ads and trackers), not in revisits, where nothing ad-related is blocked | Q20 asks for "how many ads were blocked" | y - Q20, Q26 |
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
- Q17 Same-site links (asked after a live run collected one hidden cnn.com link to cnn.com/affiliates and no ad): "Ignore same-site links (Recommended)" - NOISE-01
- Q18 Where ads come from (asked after the same run: blocked ad requests never put a click-through link on the page). First answer: "clicking the blocked or load hidden (and then click) make any real difference for who's using or the owner of the ads? If not, click the blocked". After the difference was explained (a real click-through is counted and often charged; a replayed blocked request is at most a stale view): "Load ads hidden, then click" - NOISE-19
- Q19 Request: "in the advault, list the saved links for future clicks." - NOISE-21
- Q20 Request: "in the page, show an icon that opens a widget that shows information about the ad blocking + noising, and a counter with how many ads were blocked and how many were clicked." - NOISE-22, NOISE-23, NOISE-24
- Q21 Future links on rusty://vault: "Ads waiting to be clicked, Pages to revisit" - NOISE-21
- Q22 Icon place: "Toolbar, merged with 🛡 (Recommended)" - NOISE-22, NOISE-23
- Q23 Counters: "This page, Today, All time, "Estimate cost of clicks (montly update, getting from official websites)"" - NOISE-24 (the cost estimate: Q25)
- Q24 Widget contents: "Top blocked domains, Noise status, Quick switches, Filter lists in use" - NOISE-23
- Q25 Click cost (no ad network publishes its prices; only third-party yearly benchmarks exist): "Drop the cost estimate" - the Q23 cost estimate is out of scope
- Q26 Where ads load hidden (measured on six sites: blocking 1 ad and 1,039 MB; ads loaded hidden in every tab 9 ads and 1,973 MB): "Only in the background window (Recommended)" - tabs keep blocking everything; Q18 applies to the hidden background view only; NOISE-19, NOISE-13
- Q27 Which pages the background window reopens: "Visited sites, each once a day (Recommended)" - NOISE-13, NOISE-17
- Q28 Revisit pages run ads, and the per-request check misses WebSockets and DNS rebinding (2026-12-29 spike; review-2 R6, R7): "rusty proxy" - NOISE-20
- Q29 Which page of a site is revisited, since history holds logout and confirm links (review-2 R10): "configurable, defaults to the latest page" - NOISE-13, NOISE-17
- Q31 Revisits collected 0 ads on edition.cnn.com, www.accuweather.com and www.dailymail.co.uk, because a real ad is a cross-site frame whose click-through link lives in the ad network's document; and a CNN revisit costs +341 MB against the 300 MB limit. Proposed: during a revisit, read the click-through links from each ad frame, and raise the revisit limit to 400 MB: "yes, reopen it and keep going. I wanna see it working" - NOISE-25, Goals
- Q32 Which sites are revisited (2026-12-29, replacing Q26's "Visited sites, each once a day"): "the sites to revisit are only the ones that we clicked at least ONE ad." then "ads should be captured before blocked, this way we're gonna only store websites that had at least one ad. Plus: if a website was revisited 3 times and NO ad was found, remove it from the list." - NOISE-13, NOISE-26, NOISE-27
- Q33 What counts as "the site had an ad" in a tab: "A blocked ad frame (Recommended)" - NOISE-26
- Q34 What brings a removed site back: "The next ad seen in a tab" - NOISE-26, NOISE-27
- Q35 Making clicks count (asked after "something we must be sure is that the ads are actually counting to the clicks"): "Real click in the revisit page (Recommended)" - NOISE-05, NOISE-28
- Q36 Proof of each click: "Where it landed (Recommended)" - NOISE-29
- Q37 Which clicks are real browser clicks: "this should work for both on-time clicks and revisits" - NOISE-05, NOISE-28
- Q38 What else puts a site on the revisit list, after AccuWeather was never listed because its ad script is blocked before it makes an ad frame: "Also blocked ad-loader scripts (Recommended)" (the option: a blocked frame, or a blocked script from the known ad-serving networks - Google's ad tag, Amazon ads, Prebid, Taboola, Outbrain, Criteo and similar; analytics and trackers still don't count) - NOISE-26
- Q39 When a newly listed site gets its first revisit, asked after AccuWeather was listed but due only 7 days after the visit: "the first revisit should be almost instant." - NOISE-13
- Q30 What "Clear vault" does to revisits (review-2 R5): "clear only collected ads. While testing, dont remove the ads from my vault. I wanna see it" - NOISE-12; tests and probes never touch the user's own vault

## User Stories

### P1: Hidden ads are collected ⭐ MVP

**User Story**: As a user, I want every ad Rusty hides to be kept as a record, so it can be clicked into noise and shown in the vault.

**Why P1**: Q1, Q2.

**Acceptance Criteria**:

1. **NOISE-01** WHEN Rusty's hiding (site-specific or generic, filter-lists FLT-18, FLT-19) hides an element that is a link, sits inside one, or contains one, whose address is `http` or `https` and whose site (registrable domain) is not the page's site THEN the system SHALL record one ad in the vault: the page's address, the page's site (registrable domain), the ad's link, the ad's text (at most 200 characters) or else its image's address, and the time found. No image or other page content is stored, and the page observes nothing: no element, attribute, global, message or request.
2. **NOISE-02** WHEN an ad with the same link was recorded for the same page less than 24 hours ago THEN the system SHALL not record it again.
3. **NOISE-03** WHEN recording an ad would put more than 1,000 ads in the vault THEN the system SHALL first drop the oldest ad.
4. **NOISE-04** WHEN a message claiming to be collected ads reaches the shell without the secret the shell gave the companion extension THEN the system SHALL ignore it.

**Independent Test**: Open a local page with an element the lists hide, holding a link: see one vault entry with the page, site, link and text; reload it: still one entry; post a forged ad to the shell without the secret: no entry.

### P1: Collected ads are clicked ⭐ MVP

**User Story**: As a user, I want collected ads clicked in the background with my cookies, so my tracking profile fills with noise.

**Why P1**: Q4, Q6.

**Acceptance Criteria**:

1. **NOISE-05** WHILE clicking is on and no revisit is open, every N seconds (the "Seconds between clicks" setting, 30 by default) THEN the system SHALL take the oldest ad that is selected for clicking and not yet clicked, failed or skipped, and open its link in a hidden, muted web view with no tab in the revisit environment, as a top-level navigation whose referrer is the page the ad was found on (Q35, Q37). The view runs as a revisit view does (NOISE-19, NOISE-20, the user's cookies in and out), stays open 10 seconds, and is then closed; NOISE-29 decides the outcome.
2. **NOISE-06** WHEN an ad is recorded THEN the system SHALL select it for clicking with the probability set by "Share of ads clicked" (100% by default), decided once; an ad not selected stays in the vault as "not clicked".
3. **NOISE-07** WHEN an ad is recorded on a site in "Sites never clicked" (the site itself or any subdomain) THEN the system SHALL record it as "not clicked" and never click it.
4. **NOISE-08** WHEN a click's address, or a redirect's, is not `http` or `https`, names a local-only hostname (`localhost`, or one ending in `.local`, `.localdomain`, `.lan`, `.home`, `.internal`, `.intranet`, `.corp`, `.private` or `.home.arpa`), or resolves to a loopback, private, link-local, carrier-grade NAT, multicast or reserved IPv4 or IPv6 address THEN the system SHALL not send it and mark the ad "skipped: local address".
5. **NOISE-09** WHILE clicking is off THEN the system SHALL send no click; ads are still collected.
6. **NOISE-18** WHEN a click fails (its view cannot be opened, or NOISE-29 finds it did not reach the advertiser) THEN the system SHALL try it again at a later turn, and after 3 failed attempts mark it "failed".
7. **NOISE-29** WHEN a click's view closes (NOISE-05, NOISE-28) THEN the system SHALL mark the ad clicked with the time and its landing site, the host of the view's address at that moment (Q36), when that host's site is neither the ad link's site nor the ad page's site; otherwise the attempt failed ("did not reach the advertiser") and NOISE-18 applies. The Ad Vault shows a clicked ad as "clicked <time> - <landing site>".

**Independent Test**: With a local ad server and the local-address guard pointed at a test resolver, record an ad: within one interval the server sees a GET carrying the browser's cookie for its site, and a cookie it sets is then in the browser; switch clicking off: no request.

### P1: The AdNauseam extension goes away ⭐ MVP

**User Story**: As a user, I want the 265 MB AdNauseam extension gone now that Rusty does this itself.

**Why P1**: Q5.

**Acceptance Criteria**:

1. **NOISE-16** WHEN the browser starts THEN the system SHALL not download or install AdNauseam (this retires the `adnauseam` feature's ADN-01..07). IF AdNauseam (ID `dkoaabhijcomjinndlgbmfnmnjnmdeeb`) is installed THEN the system SHALL remove it and its data, and Rusty's blocker, companion, shield and settings work as they do without it (no standby, no AdNauseam tooltip or note).

**Independent Test**: Start with AdNauseam in the profile: it is gone from the Extensions menu, the shield works, and an ad request is blocked by Rusty.

### P2: Visited sites are revisited with their ads

**User Story**: As a user, I want the sites where my tabs blocked ads reopened out of sight with their ads allowed to load, so real ads are collected and clicked while my tabs stay blocked and light.

**Why P2**: Q7, Q11, Q12, Q18, Q26, Q27, Q32, Q33, Q34.

**Acceptance Criteria**:

1. **NOISE-13** WHILE revisits are on (the default) and a site on the revisit list (NOISE-26, NOISE-27) (the page the "Revisit page" setting picks from that site's `http(s)` history entries: "Latest page", the default, is the most recent one; "Latest page without query" is the most recent one with no `?` in its address, else the site's home page; "Home page" is `https://<host>/` of the most recent one) was last visited or revisited at least D days ago (the "Days before revisit" setting, 1 by default), or has never been revisited (its first revisit is due at once, Q39) THEN the system SHALL load that page in a hidden, muted web view with no tab, keep it open for S seconds (the "Seconds per revisit" setting, 60 by default), and then close it. One page at a time, oldest due first, starting no more than one page per S seconds. Sites in "Sites never clicked", sites paused with the shield, and local addresses (NOISE-08) are not revisited. Ads found during the revisit are recorded and clicked like any others.
2. **NOISE-14** WHILE "Only when idle" is checked (unchecked by default) THEN the system SHALL start a revisit only after 2 minutes with no keyboard or mouse input in Rusty.
3. **NOISE-15** WHEN the browser closes during a revisit THEN the system SHALL drop it, and the page stays due for the next start.
4. **NOISE-25** WHILE a revisit view is open, WHEN a frame inside its page holds a link whose address is `http` or `https` and whose site is not the page's site, and the lists would block that frame's address or the link's address in a tab THEN the system SHALL record one ad in the vault as NOISE-01 does, with the link's text or image; links found in frames of the pages the user browses, and in frames the lists would not block, are never recorded. NOISE-02 applies.
5. **NOISE-19** WHILE a revisit view is open THEN the system SHALL let its requests load that the lists would block, while hiding stays on and ads are collected, and SHALL keep blocking them in every tab the user browses.
6. **NOISE-26** WHEN the lists block a frame (a `sub_frame` request) in a tab the user browses THEN the system SHALL put the site of that tab's page on the revisit list with 3 tries; a site already on it gets its 3 tries back (Q32, Q33, Q34). A blocked or stood-in script from a known ad-serving host (the ad-loader list in `noise.rs`: Google's ad tag, Amazon ads, Prebid, Taboola, Outbrain, Criteo and similar) counts as a frame (Q38). Other blocked requests, analytics and trackers included, and anything in a revisit view, never add a site. Sites the user only visits are not on the list.
7. **NOISE-28** WHILE a revisit is open and clicking is on, WHEN the page has been open 10 seconds THEN the system SHALL click, one at a time and at most 3 per revisit, each ad recorded during this revisit and selected for clicking: it shows the page in a window off every screen, presses and releases the left mouse button at the centre of the frame the ad was found in (or of the link itself, for an ad in the page), hides the page again, loads whatever the click opens in the same view (a new window included), and after 10 seconds applies NOISE-29 and loads the revisit page again for the next ad (Q35). An ad not clicked in its revisit waits for NOISE-05. The revisit's S seconds count from the last load.
8. **NOISE-27** WHEN a revisit closes after its full S seconds THEN the system SHALL give its site its 3 tries back if at least one ad was recorded during it, and otherwise take one try away; a site with no tries left leaves the revisit list (Q32) until NOISE-26 adds it again.
9. **NOISE-20** WHEN a request in a revisit view (the page, a redirect, a frame or a resource) is not `http(s)`, names a local-only hostname, or resolves to a local address (the NOISE-08 rules) THEN the system SHALL fail it without contacting it. This holds for every connection the revisit view makes, WebSockets included, and is decided on the address actually connected to (Q28: a Rusty proxy), so a name that resolves to a public address first and a local one later is still refused.

**Independent Test**: With a visited site due "now" and a test resolver, see its page requested again from a web view no tab shows, an ad request the lists block loaded there and its ad recorded, the same request still blocked in a tab, a request to a local address failed, and the view closed after the set seconds.

### P2: The Ad Vault

**User Story**: As a user, I want to see what was collected and clicked, drawn as ASCII maps.

**Why P2**: Q2, Q9, Q10.

**Acceptance Criteria**:

1. **NOISE-10** WHEN the user chooses "Ad Vault" in the ☰ menu THEN the system SHALL open `rusty://vault`, listing the vault's ads newest first, each with its site, text or image address, link, time found, and its state: "clicked <time>", "waiting", "not clicked", "failed" or "skipped: local address".
2. **NOISE-11** WHEN `rusty://vault` opens THEN the system SHALL draw three ASCII maps of clicked ads, the network being the registrable domain of an ad's link: (A) one box per network, its area by its share of clicks, labelled with its name and count when they fit; (B) a 12-week calendar, one cell per day, marked by that day's clicks (`.` 1-5, `:` 6-20, `#` 21-50, `@` 51 or more, blank for none); (C) each site, with one bar per network clicked from it and the count. Each map shows the totals: ads clicked and sites.
3. **NOISE-12** WHEN the user presses "Clear vault" and confirms THEN the system SHALL remove every collected ad and its click history, and leave revisit due dates unchanged.
4. **NOISE-21** WHEN `rusty://vault` opens THEN the system SHALL list, under "Waiting to be clicked", the ads not yet clicked in the order they will be clicked, with when the next click is due (or "clicking is off"), and under "Sites to revisit", each site's page with the date its next revisit is due (or "revisits are off").

**Independent Test**: Seed the vault with clicked ads on known days and networks: see the list and the three maps with the expected boxes, cells and bars; clear it: the page shows an empty vault.

### P2: The shield widget

**User Story**: As a user, I want the shield to show how much is blocked and to open a small panel about blocking and noise, without anything drawn in the page.

**Why P2**: Q20, Q22, Q23, Q24.

**Acceptance Criteria**:

1. **NOISE-22** WHILE a tab shows an `http(s)` page THEN the system SHALL show on the 🛡 shield the number of requests blocked on that page since it started loading ("99+" above 99), counted again from zero on each navigation, and nothing while the site is paused.
2. **NOISE-23** WHEN the user clicks the 🛡 shield THEN the system SHALL open a widget under it, in place of the one-click pause (browser-mvp ADB-08 moves into the widget), showing: the counters (NOISE-24); the five domains blocked most on this page with their counts; noise status ("Clicking on" or "off", ads waiting, the next click's time, sites due for a revisit); the switches "Pause on this site" (ADB-08's behavior) and "Click ads" (the NOISE-17 setting); links "Ad Vault" and "Settings"; and the enabled filter lists with their last update. It closes on Esc, on a click outside it, and when it opens a page.
3. **NOISE-24** WHEN the widget opens THEN the system SHALL show requests blocked and ads clicked for "This page", "Today" (since local midnight) and "All time" (since install, kept across restarts), where "This page" clicked counts the ads collected from that page that were clicked.

**Independent Test**: Load a local page whose two requests the lists block: the shield shows 2; open the widget: its counters, the blocked domains and the lists are right; switch "Pause on this site": the page reloads unblocked and the shield shows nothing; restart: "All time" is kept.

### P2: Settings

**User Story**: As a user, I want to change how much noise Rusty makes.

**Why P2**: Q6, Q7, Q11, Q14.

**Acceptance Criteria**:

1. **NOISE-17** WHEN the user opens `rusty://settings` THEN the system SHALL show an "Ad noise" section with: "Click ads" (on), "Seconds between clicks" (30; 5 to 3600), "Share of ads clicked" (100%; 0 to 100), "Sites never clicked" (empty; one site per line), "Revisit pages" (on), "Days before revisit" (1; 1 to 365), "Seconds per revisit" (60; 10 to 600), "Revisit page" ("Latest page"; or "Latest page without query", or "Home page") and "Only when idle" (off). A change applies at once and survives restarts; a value outside its range is refused with "<setting> must be between <min> and <max>" and the old value kept.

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
| NOISE-13 | P2: Visited sites are revisited with their ads | Pending |
| NOISE-14 | P2: Visited sites are revisited with their ads | Pending |
| NOISE-15 | P2: Visited sites are revisited with their ads | Pending |
| NOISE-19 | P2: Visited sites are revisited with their ads | Pending |
| NOISE-20 | P2: Visited sites are revisited with their ads | Pending |
| NOISE-10 | P2: The Ad Vault | Pending |
| NOISE-11 | P2: The Ad Vault | Pending |
| NOISE-12 | P2: The Ad Vault | Pending |
| NOISE-21 | P2: The Ad Vault | Pending |
| NOISE-22 | P2: The shield widget | Pending |
| NOISE-23 | P2: The shield widget | Pending |
| NOISE-24 | P2: The shield widget | Pending |
| NOISE-25 | P2: Visited sites are revisited with their ads | Pending |
| NOISE-26 | P2: Visited sites are revisited with their ads | Pending |
| NOISE-27 | P2: Visited sites are revisited with their ads | Pending |
| NOISE-28 | P2: Visited sites are revisited with their ads | Pending |
| NOISE-29 | P1: Collected ads are clicked | Pending |
| NOISE-17 | P2: Settings | Pending |

## Success Criteria

- [ ] With ad noise on, a page whose ads Rusty hides produces vault entries and clicks, with no new process and nothing the page can observe.
- [ ] The memory Goals hold.
