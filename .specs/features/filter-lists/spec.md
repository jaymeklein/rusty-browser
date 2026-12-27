# Configurable Filter Lists Specification

**Approved**: pending

## Problem Statement

The native ad blocker (browser-mvp ADB-01..10) uses two fixed lists, EasyList and EasyPrivacy. The user wants to add their own lists, "such as pihole", starting with hagezi's Multi PRO list (`https://cdn.jsdelivr.net/gh/hagezi/dns-blocklists@latest/adblock/pro.txt`), and asked whether the existing implementation can be reused. It can: the download, ETag refresh, 16 MiB cap, cached engine and background rebuild work for any list. What changes is that the lists become a set the user edits on `rusty://settings`. Each list is fetched and kept on its own, and each list's format (adblock syntax, hosts file, or plain domains) is detected so Pi-hole lists block exactly their domains. Lists cost memory (hagezi Pro adds about 9.5 MB), so the settings page shows that cost and warns past the browser's 30 MB budget.

## Goals

- [ ] With the three default lists on (EasyList, EasyPrivacy, hagezi Pro), the shell process stays at or below 30 MB private bytes with one blank tab (browser-mvp MEM-02's budget, now with the larger default set).
- [ ] A Pi-hole hosts file, a plain domain list and an adblock-syntax list each block their domains and subdomains, and nothing else, once added by URL.

## Out of Scope

| Item | Why |
| --- | --- |
| Lists from a local file | Q24 asked for lists by URL ("an adlist to be blocked (such as pihole)" with a URL) |
| Per-list update intervals or honouring a list's `! Expires:` | Q26: "Weekly for every list (Recommended)" |
| Pi-hole regex lists and allowlists | Not asked; adblock syntax `@@` exceptions inside a list still work |
| Scriptlet (`+js()`) and redirect rules | The browser never runs list-supplied script (N3); such rules are ignored |
| Editing a list's rules in the browser | Lists are read as published |

## Must never

| # | Must never | Criterion |
| --- | --- | --- |
| N1 | The browser fetches any URL on its own other than the enabled lists' URLs (browser-mvp PRIV-01, extended by Q24 to the lists the user added), or sends cookies or other user data with a list request | FLT-14 |
| N2 | A crash or a failed save loses the user's list set (browser-mvp DATA-01, Q22 "Data lost on crash") | FLT-12 |
| N3 | A list makes a page load a URL or run script: a hiding rule can only hide elements | FLT-13 |
| N4 | One list that fails to download or parse stops the other lists from blocking (Q25) | FLT-09 |

## External behavior

| Behavior relied on | Verified by | Evidence |
| --- | --- | --- |
| `https://cdn.jsdelivr.net/gh/hagezi/dns-blocklists@latest/adblock/pro.txt` serves an adblock-syntax list of double-pipe domain rules (`@@`-free, one `domain^` rule per line) with an ETag | sandbox | 2026-12-27: HTTP 200, 5,531,245 bytes, `ETag: W/"54666d-6c71cff069e77194"`, `[Adblock Plus]` header, `! Title: HaGeZi's Multi PRO - extended protection (recommended)`, `! Number of entries: 239274` |
| adblock-rust 0.14 `FilterFormat::Hosts` reads hosts lines (`0.0.0.0`, `127.0.0.1`, `::`, tabs, trailing `#` comments) and bare-domain lines as host rules (the same as an adblock double-pipe `host^` rule), skips `localhost`, and rejects `*.domain` | doc + sandbox | `adblock-0.14.0/src/lists.rs` `FilterFormat` docs ("some sources provide a more raw format, where each line consists of just a hostname. This option will also accept that format"); 2026-12-27 probe: `0.0.0.0 ads.hosts.example # trailing` blocked `ads.hosts.example` and `sub.ads.hosts.example`; `127.0.0.1 localhost` blocked nothing; `*.wild.example` blocked nothing |
| A bare domain read in `FilterFormat::Standard` matches that text anywhere in a URL, so a domain list must not be read as Standard | sandbox | 2026-12-27 probe: `ads.domain.example` in Standard blocked `https://news.example/ads.domain.example` |
| The engine's memory grows with its rules: EasyList + EasyPrivacy +7.8 MB (6.4 MB serialized); with hagezi Pro +17.3 MB (15.9 MB serialized); a check takes 0.84 µs; a build takes 0.3 s | sandbox | 2026-12-27 release-build probe, deserialized engine, process private bytes |

## Assumptions & Open Questions

| Assumption / decision | Chosen default | Rationale | Confirmed? |
| --- | --- | --- | --- |
| A list's format is detected from its text, not chosen by the user | Hosts format when at least 90% of its rule lines are a hostname with an optional leading IP; otherwise adblock syntax | Q27 asked for all three formats to load; the probe shows a wrong format over-blocks, and detection needs no user decision | y - Q27 |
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

## User Stories

### P1: Manage filter lists on the settings page ⭐ MVP

**User Story**: As a user, I want to add, switch off and remove filter lists on `rusty://settings` so that I block what I choose, Pi-hole lists included.

**Why P1**: Q23 asked for it.

**Acceptance Criteria**:

1. **FLT-01** WHEN `rusty://settings` opens THEN the system SHALL show a "Filter lists" section with one row per list: its title (the list's `! Title:` line, else its URL's host), URL, rule count, last successful update ("Never" before the first) and an on/off switch, plus the filter engine's size as "Filter engine: N MB".
2. **FLT-02** WHEN no list set has been saved THEN the system SHALL use the three default lists EasyList (`https://easylist.to/easylist/easylist.txt`), EasyPrivacy (`https://easylist.to/easylist/easyprivacy.txt`) and HaGeZi Multi PRO (`https://cdn.jsdelivr.net/gh/hagezi/dns-blocklists@latest/adblock/pro.txt`), all on, and SHALL show no Remove button on a default list.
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
2. **FLT-13** WHEN the engine returns a hiding selector that contains `{`, `}`, `;`, `@`, `url(`, `image-set(`, `\` or a quote THEN the system SHALL leave that selector out of the page stylesheet; and the system SHALL apply only request blocking and hiding from lists, never their scriptlet or redirect rules.
3. **FLT-14** WHEN the browser downloads a list THEN the system SHALL request only that list's URL, without cookies, and SHALL make no other request of its own for lists.

**Independent Test**: Add a list with `##body{background:url(https://evil.example/)}` and `##.ad`: see `.ad` hidden and no request to `evil.example`; kill the browser right after adding a list and restart: the list is still there.
