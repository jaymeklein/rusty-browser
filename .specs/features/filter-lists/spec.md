# Configurable Filter Lists Specification

**Approved**: 2026-12-27 - user: "Apply both, re-approve" (after plan review R7, R9; earlier: "Approve the spec" twice)

## Problem Statement

The native ad blocker (browser-mvp ADB-01..10) uses two fixed lists, EasyList and EasyPrivacy. The user wants to add their own lists, "such as pihole", starting with hagezi's Multi PRO list (`https://cdn.jsdelivr.net/gh/hagezi/dns-blocklists@latest/adblock/pro.txt`), and asked whether the existing implementation can be reused. It can: the download, ETag refresh, 16 MiB cap, cached engine and background rebuild work for any list. What changes is that the lists become a set the user edits on `rusty://settings`. Each list is fetched and kept on its own, and each list's format (adblock syntax, hosts file, or plain domains) is detected so Pi-hole lists block exactly their domains. Lists cost memory (hagezi Pro adds about 9.5 MB), so the settings page shows that cost and warns past the browser's 30 MB budget.

The user then asked that "the adblocking must not be detected", pointing at two ad-blocker testers (testyourbrowser.com and adblockbench.com). Those testers count a blocked ad as "detected", so what is built is what defeats real sites' anti-adblock walls (Q33): harmless stand-ins for blocked ad scripts, uBlock Origin's scriptlets for the per-site fixes in uBlock Origin's own lists, generic element hiding, and no trace of the blocker that a page can read. uBlock Origin's resources are GPLv3 and the project is MIT/Apache, so they are downloaded from uBlock Origin's own releases rather than shipped (Q36). Scriptlets and hiding reach pages through a hidden extension the browser generates from its filter lists: Chromium injects its files only into the sites they name, before the page's own scripts, and pages cannot see its stylesheets.

## Goals

- [ ] With the seven default lists and the uBlock Origin resources loaded, the shell process stays at or below 30 MB private bytes with one blank tab (browser-mvp's first Goal, now with the larger default set).
- [ ] A Pi-hole hosts file, a plain domain list and an adblock-syntax list each block their domains and subdomains, and nothing else, once added by URL.
- [ ] On testyourbrowser.com's ad-blocker test, "Page element filtering" and "Advertising network request" both report Blocked; on adblockbench.com the cosmetic signal reports no leaked bait ads.
- [ ] Five loaded tabs with generic hiding, stand-ins and scriptlets on use no more memory (whole process tree) than the same five tabs without them, plus 2%.

## Out of Scope

| Item | Why |
| --- | --- |
| Lists from a local file | Q24 asked for lists by URL ("an adlist to be blocked (such as pihole)" with a URL) |
| Per-list update intervals or honouring a list's `! Expires:` | Q26: "Weekly for every list (Recommended)" |
| Pi-hole regex lists and allowlists | Not asked; adblock syntax `@@` exceptions inside a list still work |
| Scriptlets (`+js()`) from lists the user adds | Q38: "Default lists only (Recommended)"; their blocking and hiding rules still apply |
| Procedural hiding (`:has-text()`, `:upward()`, `:remove()`, `:style()` and the like) | Not asked; such rules are ignored |
| Making the ad-blocker test sites report "not detected" | They count any blocked ad as detected (Q33); real sites' walls are the target |
| Editing a list's rules in the browser | Lists are read as published |

## Must never

| # | Must never | Criterion |
| --- | --- | --- |
| N1 | The browser fetches any URL on its own other than the enabled lists' URLs and the uBlock Origin release files of FLT-15 (browser-mvp PRIV-01, extended by Q24 and Q36), or sends cookies or other user data with such a request | FLT-14 |
| N2 | A crash or a failed save loses the user's list set (browser-mvp DATA-01, Q22 "Data lost on crash") | FLT-12 |
| N3 | A list the user added runs script in a page, or any hiding rule does more than hide (Q38) | FLT-13 |
| N4 | One list that fails to download or parse stops the other lists from blocking (Q25) | FLT-09 |
| N5 | The blocker leaves a trace a page's scripts can read: an element, a stylesheet in `document.styleSheets`, a global variable or an attribute it added (Q31 "The adblocking must not be detected") | FLT-19 |
| N6 | Code from anywhere but a uBlock Origin release runs as a scriptlet or stand-in (Q36 "Download from uBO, pinned") | FLT-15 |

## External behavior

| Behavior relied on | Verified by | Evidence |
| --- | --- | --- |
| `https://cdn.jsdelivr.net/gh/hagezi/dns-blocklists@latest/adblock/ultimate.txt` serves an adblock-syntax list of double-pipe domain rules with an ETag | sandbox | 2026-12-27: HTTP 200, 6,920,790 bytes, `ETag: W/"699a56-52964d800b939b5d"`, `[Adblock Plus]` header, title "HaGeZi's Multi ULTIMATE" |
| `https://secure.fanboy.co.nz/fanboy-cookiemonster.txt` serves an adblock-syntax list (network and hiding rules, no `+js` rules) with an ETag | sandbox | 2026-12-27: HTTP 200, 914,852 bytes, `ETag: W/"6b30efc4-4c01d"`, `[Adblock Plus 2.0]` header, title "Easylist Cookie List", 0 `+js(` lines |
| `https://cdn.jsdelivr.net/gh/hagezi/dns-blocklists@latest/adblock/pro.txt` serves an adblock-syntax list of double-pipe domain rules (`@@`-free, one `domain^` rule per line) with an ETag | sandbox | 2026-12-27: HTTP 200, 5,531,245 bytes, `ETag: W/"54666d-6c71cff069e77194"`, `[Adblock Plus]` header, `! Title: HaGeZi's Multi PRO - extended protection (recommended)`, `! Number of entries: 239274` |
| adblock-rust 0.14 `FilterFormat::Hosts` reads hosts lines (`0.0.0.0`, `127.0.0.1`, `::`, tabs, trailing `#` comments) and bare-domain lines as host rules (the same as an adblock double-pipe `host^` rule), skips `localhost`, and rejects `*.domain` | doc + sandbox | `adblock-0.14.0/src/lists.rs` `FilterFormat` docs ("some sources provide a more raw format, where each line consists of just a hostname. This option will also accept that format"); 2026-12-27 probe: `0.0.0.0 ads.hosts.example # trailing` blocked `ads.hosts.example` and `sub.ads.hosts.example`; `127.0.0.1 localhost` blocked nothing; `*.wild.example` blocked nothing |
| A bare domain read in `FilterFormat::Standard` matches that text anywhere in a URL, so a domain list must not be read as Standard | sandbox | 2026-12-27 probe: `ads.domain.example` in Standard blocked `https://news.example/ads.domain.example` |
| uBlock Origin 1.78.2 at `https://cdn.jsdelivr.net/gh/gorhill/uBlock@<tag>/src/...` publishes 27 scriptlet modules in `js/resources/` (148 declarations, as `registerScriptlet(fn, {name, aliases, dependencies})` or `builtinScriptlets.push({...})` after column-0 `function` blocks), 56 stand-in files in `web_accessible_resources/` and their index `js/redirect-resources.js`; `https://data.jsdelivr.com/v1/packages/gh/gorhill/uBlock` lists its tags, newest first, betas marked `b` | sandbox | 2026-12-27: tags `1.78.3b3`, `1.78.3b2`, `1.78.3b1`, `1.78.3b0`, `1.78.2`; 534 KB of files; 6 stand-ins named in the index were missing from jsDelivr's flat listing but served at their path |
| adblock-rust 0.14 runs function-style (`fn/javascript`) resources with dependencies, gates each by a per-list `PermissionMask`, and answers a matching `$redirect` with a `data:` URL; its own assembler reads only uBO's old scriptlet format | doc + sandbox | `resource_storage.rs` (`get_scriptlet_resources`, `get_redirect_resource`), `resource_assembler.rs` ("The newer format ... it's recommended to transform them into Resources using JS code"); 2026-12-27 spike: a Rust conversion produced 144 of 148 scriptlets; 378 of 400 sampled scriptlet hosts got code, all 378 valid JavaScript to Node 26; a scriptlet in a list parsed without the permission bit injected nothing; adsbygoogle on `3dzip.org` and `fuckadblock-3.2.js` anywhere got `data:application/javascript` |
| A manifest-declared MV3 content script with `"world": "MAIN"`, `"run_at": "document_start"` and `"css"`, in an unpacked extension pinned by a manifest `key`, runs before the page's head script on every navigation, hides with its CSS, and adds nothing to `document.styleSheets`, `<style>` elements or `window` | sandbox | 2026-12-27 WebView2 spike: three navigations reported `seen:ext-ran`, `.ad-box` display `none`, `sheets=0`, `styles=0`, no new globals; a same-origin iframe reported `none` (to verify in the build) |
| A script added with `AddScriptToExecuteOnDocumentCreated` during `NavigationStarting` takes effect one navigation late; one registered for every document costs about 5 MB per tab | sandbox | 2026-12-27 spikes: page `pN` saw the script added for `pN-1` on all 11 navigations; five tabs 468 MB with a 527 KB bootstrap against 443 MB without (two runs each). Hence the extension route |
| uBlock Origin's lists at `https://ublockorigin.github.io/uAssets/filters/{filters,quick-fixes,unbreak}.txt` hold the per-site anti-adblock fixes: 2,365 and 240 `+js()` rules; EasyList has none | sandbox | 2026-12-27: 454,897, 90,027 and 282,529 bytes |
| A 217 KB stylesheet of the 13,679 generic EasyList/EasyPrivacy/uBO selectors, injected as content-script CSS on all pages, costs no measurable memory | sandbox | 2026-12-27: five loaded tabs 410 MB with it against 446 MB without (two runs each; some test-page elements matched and were hidden) |
| The engine's memory grows with its rules: EasyList + EasyPrivacy +7.8 MB (6.4 MB serialized); with hagezi Pro +17.3 MB (15.9 MB serialized); a check takes 0.84 µs; a build takes 0.3 s | sandbox | 2026-12-27 release-build probe, deserialized engine, process private bytes |

## Assumptions & Open Questions

| Assumption / decision | Chosen default | Rationale | Confirmed? |
| --- | --- | --- | --- |
| A list's format is detected from its text, not chosen by the user | Hosts format when at least 90% of its rule lines are a hostname with an optional leading IP; otherwise adblock syntax | Q27 asked for all three formats to load; the probe shows a wrong format over-blocks, and detection needs no user decision | y - Q27 |
| "Pinned to uBO's release tags" | The newest tag from jsDelivr's list that is digits and dots only (no beta suffix), with every file fetched at that exact tag | Q36's words; a beta is not a release | y - Q36 |
| The generated extension | Hidden from the Extensions menu and `rusty://extensions`, like WebView2's own Microsoft extensions | It is part of the blocker, switched with it, not a user extension | y - Q39 |
| A Pi-hole `*.domain` wildcard line | Read as `domain`, which blocks the domain and its subdomains | Hosts format rejects the wildcard (probe); blocking the parent too is what a DNS blocker's wildcard list intends | y - Q27 |

**Open questions:** none - all resolved or logged above.

## Answers

- Q23 Request (2026-12-27): "Allow us to configure an adlist to be blocked (such as pihole). Can we reuse what we already have implemented? https://cdn.jsdelivr.net/gh/hagezi/dns-blocklists@latest/adblock/pro.txt" - Problem Statement, criteria FLT-01, FLT-03, FLT-05
- Q24 Where to manage lists: "rusty://settings section (Recommended)" - criteria FLT-01, FLT-03, FLT-06, FLT-07
- Q25 Defaults for a fresh install: "Also hagezi Pro by default" - Goals, criterion FLT-02
- Q26 Past the memory budget: "Warn, but let me (Recommended)" - criterion FLT-11
- Q27 Formats: "Adblock syntax, Hosts files (Pi-hole), Plain domain lists" - criteria FLT-05, FLT-13
- Q28 A failed list: "Others update, it keeps its copy (Recommended)" - criteria FLT-08, FLT-09
- Q29 Refresh: "Weekly for every list (Recommended)" - criterion FLT-10
- Q30 Default lists: "Switch off only (Recommended)" - criteria FLT-02, FLT-07
- Q31 Request (mid-design, 2026-12-27): "Now you also consider this website: https://testyourbrowser.com/ad-blocker-test The adblocking must not be detected" - Problem Statement, Goals, criterion FLT-19
- Q32 Request: "Also this one: https://adblockbench.com/#fix-enable-cosmetic it helps you find more detected or leaked ads" - Goals, criterion FLT-18
- Q33 What "not detected" means: "Beat anti-adblock walls (Recommended)" - Problem Statement, criteria FLT-16, FLT-17, FLT-19
- Q34 Generic hiding: "Generic, watching changes (Recommended)" - criterion FLT-18
- Q35 Where the work goes: "Fold it into filter-lists" - criteria FLT-15, FLT-16, FLT-17, FLT-18, FLT-19, FLT-20, FLT-21 added to this spec
- Q36 uBlock Origin code: "Download from uBO, pinned (Recommended)" - criteria FLT-15, FLT-16, FLT-17
- Q37 uBlock Origin's lists: "Yes, on by default (Recommended)" - criterion FLT-02
- Q38 Which lists may run scriptlets: "Default lists only (Recommended)" - criteria FLT-13, FLT-17
- Q39 The generated extension in the extension lists: "Hidden (Recommended)" - criterion FLT-21, Assumptions
- Q40 Plan review R7 and R9 (the uBO downloads in N1/FLT-14; the memory goal's six lists): "Apply both, re-approve" - Goals, N1, criterion FLT-14
- Q41 Check C3, measured +23 to 27 MB (about +10%) for five tabs with the companion, against a +2% target: "Accept +10% (Recommended)" - criteria FLT-17, FLT-18: their memory cost, check C3 in tasks.md (target at most +12%)
- Q42 Request (2026-12-27): "This link has 50+ reachable ads: https://superadblocktest.com/" - criteria FLT-02, FLT-22
- Q43 How far default blocking goes (64 of 482 test hosts reachable with the six defaults): "HaGeZi Ultimate + Cookie list (Recommended)" - criteria FLT-02 (Ultimate replaces Pro, the Cookie List added), FLT-22, Goals (seven default lists)

## User Stories

### P1: Manage filter lists on the settings page ⭐ MVP

**User Story**: As a user, I want to add, switch off and remove filter lists on `rusty://settings` so that I block what I choose, Pi-hole lists included.

**Why P1**: Q23 asked for it.

**Acceptance Criteria**:

1. **FLT-01** WHEN `rusty://settings` opens THEN the system SHALL show a "Filter lists" section with one row per list: its title (the list's `! Title:` line, else its URL's host), URL, rule count, last successful update ("Never" before the first) and an on/off switch, plus the filter engine's size as "Filter engine: N MB".
2. **FLT-02** WHEN no list set has been saved THEN the system SHALL use the seven default lists EasyList (`https://easylist.to/easylist/easylist.txt`), EasyPrivacy (`https://easylist.to/easylist/easyprivacy.txt`), HaGeZi Multi ULTIMATE (`https://cdn.jsdelivr.net/gh/hagezi/dns-blocklists@latest/adblock/ultimate.txt`), EasyList Cookie List (`https://secure.fanboy.co.nz/fanboy-cookiemonster.txt`), uBlock filters (`https://ublockorigin.github.io/uAssets/filters/filters.txt`), uBlock filters - Quick fixes (`https://ublockorigin.github.io/uAssets/filters/quick-fixes.txt`) and uBlock filters - Unbreak (`https://ublockorigin.github.io/uAssets/filters/unbreak.txt`), all on, and SHALL show no Remove button on a default list.
3. **FLT-03** WHEN the user enters a URL in "Add list URL" and chooses Add THEN the system SHALL add it as an enabled list, download it at once, rebuild the engine, and show its row with its rule count; an address that is not `http://` or `https://` SHALL be refused with "Enter an http:// or https:// address", and a URL already in the set with "That list is already added".
4. **FLT-04** WHEN a list is added, switched or removed THEN the system SHALL rebuild the engine in the background from the cached copies of the enabled lists, downloading only a list that has no cached copy, and SHALL keep blocking with the previous engine until the new one loads.
5. **FLT-05** WHEN a list's rule lines (lines that are not blank and do not start with `!` or `#`) are at least 90% hostnames, each with an optional leading `0.0.0.0`, `127.0.0.1`, `::` or `::1` THEN the system SHALL read it as a hosts list, treating `*.domain` as `domain`, so each entry blocks that host and its subdomains and nothing else; any other list SHALL be read as adblock syntax.
6. **FLT-06** WHEN the user switches a list off THEN the system SHALL stop applying its rules once the rebuilt engine loads, keep its cached copy, and not fetch it until it is switched on again.
7. **FLT-07** WHEN the user removes a list they added THEN the system SHALL drop it from the set, delete its cached copy and ETag, and rebuild the engine.

**Independent Test**: On `rusty://settings`, add a local hosts list containing `0.0.0.0 ads.test.example`, see its row with 1 rule, and see `https://ads.test.example/x.js` blocked and `https://news.example/ads.test.example` not; switch it off and see the request pass; remove it and see its cached file gone.

---

### P1: Lists stay current and fail safely ⭐ MVP

**User Story**: As a user, I want my lists kept up to date without one broken list breaking the others so that blocking keeps working.

**Why P1**: Q28 and Q29.

**Acceptance Criteria**:

1. **FLT-08** WHEN a list's download fails (an HTTP error, a timeout, or a body over 16 MiB) THEN the system SHALL keep that list's last cached copy in the engine, or leave it out when it has none, and show "Download failed: <reason>" on its row until a later download succeeds.
2. **FLT-09** WHEN one or more lists fail to download THEN the system SHALL still update and apply every list that succeeded.
3. **FLT-10** WHEN the last list check was 7 days or more ago, or the user chooses "Update now" THEN the system SHALL fetch every enabled list with its stored ETag, store and apply the ones that changed, and record the check time.

**Independent Test**: With two local lists, make one answer 404: see the other's new rule applied and the failed row show "Download failed: HTTP 404" while its old rule still blocks; advance the test clock 7 days and see both fetched with their ETags.

---

### P1: Memory cost shown and warned ⭐ MVP

**User Story**: As a user who cares about RAM, I want to see what my lists cost and be warned when they take the browser past its budget so that I can choose.

**Why P1**: Q0 (lowest RAM) and Q26.

**Acceptance Criteria**:

1. **FLT-11** WHEN a rebuilt engine loads and the shell process then uses more than 30 MB private bytes THEN the system SHALL show "Filter lists use N MB; the browser now uses M MB, over its 30 MB budget" in the status bar and on the settings page, and SHALL keep every list the user chose.

**Independent Test**: With a stub that reports 31 MB for the shell, rebuild and see the warning text with both numbers; with 20 MB, see none.

---

### P1: The list set is safe ⭐ MVP

**User Story**: As a user, I want my lists kept across restarts and crashes, and lists never able to do more than block, so that adding a list is safe.

**Why P1**: N1-N3.

**Acceptance Criteria**:

1. **FLT-12** WHEN the list set changes THEN the system SHALL save it with the atomic write and failed-save handling of browser-mvp DATA-01 and DATA-04, and a restart SHALL restore every list with its on/off state.
2. **FLT-13** WHEN a hiding selector contains `{`, `}`, `;`, `@`, `url(`, `image-set(`, `\` or a quote THEN the system SHALL leave it out of every stylesheet; and a scriptlet rule from a list that is not a default list SHALL run nothing.
3. **FLT-14** WHEN the browser downloads a list or the uBlock Origin copy THEN the system SHALL request only that list's URL or the FLT-15 release files, without cookies, and SHALL make no other request of its own for ad blocking.
4. **FLT-22** WHEN a list set saved before HaGeZi Multi ULTIMATE became a default holds HaGeZi Multi PRO (`https://cdn.jsdelivr.net/gh/hagezi/dns-blocklists@latest/adblock/pro.txt`) THEN the system SHALL put HaGeZi Multi ULTIMATE in its place with the same on/off state, and SHALL keep a PRO list in a set that already holds ULTIMATE.

**Independent Test**: Add a list with `##body{background:url(https://evil.example/)}` and `##.ad`: see `.ad` hidden and no request to `evil.example`; kill the browser right after adding a list and restart: the list is still there.

---

### P1: Ad blocking that pages cannot detect ⭐ MVP

**User Story**: As a user, I want sites' anti-adblock checks to find nothing so that I get no "disable your ad blocker" walls while ads stay blocked.

**Why P1**: Q31-Q34.

**Acceptance Criteria**:

1. **FLT-15** WHEN the lists are checked (first start, weekly, "Update now") THEN the system SHALL fetch uBlock Origin's scriptlet modules, stand-in files and stand-in index from `https://cdn.jsdelivr.net/gh/gorhill/uBlock@<tag>/` at the newest release tag (digits and dots only) that jsDelivr lists, keep the last complete copy when any file fails, and run as a scriptlet or stand-in only code from such a copy; with no copy, blocking and hiding SHALL continue without stand-ins or scriptlets.
2. **FLT-16** WHEN a blocked request matches a redirect rule naming a stand-in in the uBlock Origin copy THEN the system SHALL answer it with HTTP 200, that stand-in's content and MIME type, without contacting the server.
3. **FLT-17** WHEN a document in any frame starts loading on a host for which a default list has scriptlet rules THEN the system SHALL run those scriptlets in the page's own JavaScript world before any of the document's scripts, and SHALL run no scriptlet in documents on other hosts.
4. **FLT-18** WHEN an http or https page loads THEN the system SHALL hide every element, including elements added later, that matches a generic hiding selector of an enabled list, except on a host with a `$generichide` exception and except selectors a `#@#` rule excepts for that host.
5. **FLT-19** WHILE the ad blocker is on THEN the system SHALL add no element, no entry in `document.styleSheets`, no global variable and no attribute that a page's scripts can read, for site-specific hiding, generic hiding and scriptlets alike.
6. **FLT-20** WHEN the user pauses the ad blocker on a host (browser-mvp ADB-08) THEN the system SHALL also stop stand-ins, scriptlets and generic and site-specific hiding on that host once the page reloads.
7. **FLT-21** WHEN the Extensions menu or `rusty://extensions` lists extensions THEN the system SHALL leave out the extension the ad blocker generates.

**Independent Test**: With a local uBlock Origin copy and a default list holding `localhost##+js(set-constant, adblockDetected, false)`, `||localhost^*/ads.js$script,redirect=noopjs` and `##.ad-box`, load a local page whose head script reads `window.adblockDetected` and requests `/ads.js`: see `false`, the stand-in served with status 200, `.ad-box` hidden, `document.styleSheets.length` unchanged, and no new global; pause the host and reload: none of it applies.

