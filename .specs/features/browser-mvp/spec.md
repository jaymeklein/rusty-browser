# Rusty Browser MVP Specification

**Approved**: 2026-12-27 - user: "Re-approve the spec" (after review changes R9, R14, R15; first approval: "Approve the spec")

## Problem Statement

Modern browsers use a lot of memory: every tab keeps a renderer alive, the browser UI is itself web content, and ad blocking runs as a JavaScript extension. The user wants a web browser written in Rust that uses as little RAM as possible and can still install Chrome Web Store extensions. Rust gives a small native shell, and the only embeddable engine with a Chrome extension API is Chromium through Microsoft WebView2, so the browser is a native Rust shell around a single shared WebView2 engine with an aggressive tab memory policy and a native Rust ad blocker (Brave's adblock-rust).

## Goals

- [ ] The browser shell process (`rusty-browser.exe`, excluding WebView2 child processes) stays at or below 30 MB private bytes with one tab open on a blank page.
- [ ] With 10 tabs open, of which 9 have been hidden for more than 15 minutes (default discard time), the browser's whole process tree (shell + WebView2 processes) uses no more than 10% more private bytes than the same session with only the active tab open.
- [ ] A Chrome Web Store extension (reference: uBlock Origin Lite, `ddkjiahejlhfcafbddmgiahcphecmpfh`) installs from its store link, runs in every tab, keeps its store ID, and opens its popup from the toolbar.
- [ ] Ads and trackers listed in EasyList and EasyPrivacy are blocked natively, with no extension installed.

## Out of Scope

| Feature | Reason |
| --- | --- |
| macOS and Linux builds | Q1: Windows only. WebView2 is the only embeddable engine with a Chrome extension API. |
| HTML/CSS browser UI | Q2: native Win32 controls, to avoid a renderer process for the UI. |
| Encrypted password vault and autofill | Q5: "nvm about the vault". The Q6 autofill answer lapses with it. |
| Session restore (reopening previous tabs) | Not selected for the MVP in Q3. |
| Extension auto-update from the Chrome Web Store | Not chosen for the MVP; installing again from the store replaces the extension with the current version (EXT-12). |
| Toolbar badges and `chrome.action.onClicked` for extensions without a popup | WebView2 hosts no extension UI entry points (External behavior); only popup pages and options pages are reachable (EXTP-02, EXTP-04). |
| Generic cosmetic filtering and scriptlet injection | Q10: network blocking plus site-specific cosmetic rules only. |
| Custom downloads UI, find-in-page, print UI, multiple profiles, InPrivate, sync | Not requested. WebView2's built-in download and print dialogs stay as the engine provides them. |
| Changing the search engine | Q8 fixes DuckDuckGo; `rusty://settings` holds only the tab memory times (Q17). |
| Encryption at rest of cookies | WebView2 documentation does not state it; the browser relies on the engine's storage and makes no claim. |

---

## Must never

| # | Must never | Criterion |
| --- | --- | --- |
| N1 | A website calls a privileged browser command (the part of Q7 "Vault secrets leak" that outlives the vault: "a website can never ... call privileged browser commands") | SEC-01 |
| N2 | User data is sent out: "No telemetry. The only network calls the browser makes on its own are the ones you trigger", plus the weekly filter-list download approved in Q9 | PRIV-01 |
| N3 | Data is lost on a crash: history, bookmarks and the extension list are corrupted by a crash mid-write | DATA-01 |
| N4 | A tampered or corrupt Chrome Web Store download is installed (Q12 "Verify and refuse") | EXT-06 |

## External behavior

| Behavior relied on | Verified by | Evidence |
| --- | --- | --- |
| `https://clients2.google.com/service/update2/crx?response=redirect&prodversion=131.0.0.0&acceptformat=crx2,crx3&x=id%3D<ID>%26uc` redirects to a CRX3 file (`Cr24`, version 3) for a published ID and answers 404 for an unknown ID | sandbox | 2026-12-27: uBOL ID returned 200 after redirect, 9,422,984 bytes, header `43 72 32 34 03 00 00 00`; ID `aaaa…a` returned 404 |
| A Web Store CRX3 header carries three proofs: the developer RSA key (whose derived ID equals the store ID), Google's publisher RSA key, and an ECDSA key | sandbox | 2026-12-27: uBOL CRX proofs derived IDs `lfoeajgc…`, `ddkjiahe…` (store ID), and ECDSA `gbphpckg…` |
| `ICoreWebView2Profile7::AddBrowserExtension` persists the extension in the profile, runs it immediately, reinstalls when the same folder is added again, and keeps the later of two extensions with the same ID | doc + sandbox | https://learn.microsoft.com/en-us/microsoft-edge/webview2/reference/win32/icorewebview2profile7 ("the extension is persisted in the corresponding profile", "Extension is running right after installation"); 2026-12-27 spike installed uBOL with hr=Ok |
| An unpacked extension whose manifest has `"key"` set to the CRX developer public key gets the Chrome Web Store ID; without it the ID is derived from the folder path | sandbox | 2026-12-27 spike: without key → `dlbdhfiomoiiefcbbhhnjmhpnfibefbo`; with key → `ddkjiahejlhfcafbddmgiahcphecmpfh` |
| A Web Store package loads unpacked once its `_metadata/` folder is removed | sandbox | 2026-12-27 spike: uBOL with `_metadata` removed loaded, name resolved to "uBlock Origin Lite" |
| Navigating a WebView2 to `chrome-extension://<id>/<default_popup>` renders the extension's popup page | sandbox | 2026-12-27 spike: `chrome-extension://ddkjiah…/popup.html` loaded, title "uBlock Origin Lite", 65 elements rendered |
| `GetBrowserExtensions` also lists Microsoft component extensions the user never installed | sandbox | 2026-12-27 spike: fresh profile listed "Microsoft Clipboard Extension" and "Microsoft Edge PDF Viewer" |
| `ICoreWebView2BrowserExtension::Enable` applies immediately to all webviews of the profile and persists; `Remove` persists and a second `Remove` raises an error | doc | https://learn.microsoft.com/en-us/microsoft-edge/webview2/reference/win32/icorewebview2browserextension |
| WebView2 hosts no extension UI entry points (icon, badge, popup) | doc | profile7 page: "will have missing UI entry points due to the lack of browser UI elements to host these entry points in WebView2" |
| Extensions need WebView2 Runtime ≥ 120.0.2210.55; this machine has 159.0.4402.78 | doc + sandbox | wry `with_browser_extensions_enabled` docs; registry `EdgeUpdate\Clients\{F3017226…}` pv = 159.0.4402.78 on 2026-12-27 |
| `WebResourceRequested` lets the host answer a request with its own response (blocking it); it needs at least one filter added before the main navigation; `ICoreWebView2_22::AddWebResourceRequestedFilterWithRequestSourceKinds` extends it to service and shared workers, added on one webview per profile | doc | https://learn.microsoft.com/en-us/microsoft-edge/webview2/reference/win32/icorewebview2 and …/icorewebview2_22 |
| `TrySuspend` requires `IsVisible = false`, pauses timers and animations, sets the memory target to low, and the webview resumes automatically when it becomes visible; Microsoft advises "It is not advisable to mix" `TrySuspend`/`Resume` with setting `MemoryUsageTargetLevel` | doc | https://learn.microsoft.com/en-us/microsoft-edge/webview2/reference/win32/icorewebview2_3 and …/icorewebview2_19 |
| `ICoreWebView2_8::IsDocumentPlayingAudio` is true while any audio plays (even muted) and raises `IsDocumentPlayingAudioChanged` | doc | https://learn.microsoft.com/en-us/microsoft-edge/webview2/reference/win32/icorewebview2_8 |
| The WebView2 user data folder stores cookies, LocalStorage and IndexedDB, and its lifetime is controlled by the host app | doc | https://learn.microsoft.com/en-us/microsoft-edge/webview2/concepts/user-data-folder |
| `https://easylist.to/easylist/easylist.txt` and `…/easyprivacy.txt` answer 200 with an `ETag`, `Cache-Control: max-age=7200` and no `Set-Cookie` | sandbox | 2026-12-27: 2,249,821 and 1,536,201 bytes, ETags `W/"6b312155-22545d"` and `W/"6b312155-1770c9"` |
| adblock-rust's `Engine::check_network_request`, `url_cosmetic_resources` and `serialize`/`deserialize`; a serialized engine is not guaranteed to load in another crate version | doc | Context7 `/brave/adblock-rust`, `src/engine.rs` doc comments |

## Assumptions & Open Questions

| Assumption / decision | Chosen default | Rationale | Confirmed? |
| --- | --- | --- | --- |
| WebView2's advice not to mix `MemoryUsageTargetLevel` with `TrySuspend` | Use only `TrySuspend`/`Resume`; no separate low-memory step | Q13 chose suspend-then-discard, which needs no low-memory step; the code follows the vendor's documented path | y - Q13 |

**Open questions:** none - all resolved or logged above.

## Answers

- Q0 Main idea (sent mid-build): "the main idea is to use as less ram as possible. Modern browsers tend to be really memory consuming and rust can help with that" - Goals, criteria MEM-01, MEM-02, MEM-03, MEM-04, MEM-05, ADB-01
- Q1 Platforms: "Windows only (Recommended)" - Out of Scope (macOS and Linux), criterion MEM-01
- Q2 UI technology: "Native Win32 controls (Recommended)" - criterion MEM-02, Out of Scope (HTML/CSS UI)
- Q3 MVP features: "Install CWS extensions, History + bookmarks, Manage extensions, encrypted password vault" - criteria EXT-01 to EXT-14, HIST-01 to HIST-07, BOOK-01 to BOOK-05, EXTM-01 to EXTM-04; vault withdrawn by Q5; session restore → Out of Scope
- Q4 Tab memory: "Balanced (Recommended)" - criteria MEM-06; the times are replaced by Q13
- Q5 Vault key: "nvm about the vault. What is the best approach to save sessions (gmail, twitch, etc)?" - vault → Out of Scope; sessions answered by criteria SESS-01, SESS-02
- Q6 Vault autofill: "Offer save + fill on click (Recommended)" - lapsed with the vault (Q5) → Out of Scope
- Q7 Must never: "Vault secrets leak, User data sent out, Data lost on crash, Try to built the brave ad-blocker with it: https://github.com/brave/adblock-rust" - N1 (SEC-01, SEC-02), N2 (PRIV-01, PRIV-02), N3 (DATA-01, DATA-02, DATA-03), ad blocker criteria ADB-01 to ADB-07
- Q8 Search engine: "DuckDuckGo (Recommended)" - criterion NAV-03
- Q9 Filter lists: "Auto-update weekly (Recommended)" - criteria ADB-03, ADB-04, ADB-05, ADB-06, PRIV-01
- Q10 Ad-block depth: "Network + site cosmetic (Recommended)" - criteria ADB-01, ADB-02, Out of Scope (generic cosmetic)
- Q11 Extension popups: "Extensions menu + popup (Recommended)" - criteria EXTP-01, EXTP-02, EXTP-03, EXTP-04
- Q12 CRX verification: "Verify and refuse (Recommended)" - N4, criteria EXT-05, EXT-06, EXT-07
- Q13 Hidden tabs: "suspend at 5, discard at 15 (both configurable). Allow me to prevent a tab from being discarded or suspended." - criteria MEM-03, MEM-04, MEM-08, MEM-09, MEM-10, Assumptions (no low-memory step)
- Q14 Management pages: "Internal HTML pages in a tab (Recommended)" - criteria EXTM-01, HIST-04, BOOK-04, MEM-01
- Q15 Site pause: "Yes, include it (Recommended)" - criteria ADB-08, ADB-09, ADB-10
- Q16 New tab: "DuckDuckGo home page" - criteria TAB-01, TAB-02
- Q17 Where to configure: "rusty://settings page (Recommended)" - criteria MEM-08, MEM-09, MEM-10
- Q18 Download size limits (review R14): "CRX 256 MiB, list 16 MiB (Recommended)" - criteria EXT-10, ADB-06
- Q19 Save failure (review R15): "Keep, retry, tell me (Recommended)" - criterion DATA-04
- Q20 Extension registry (review R9): "Yes, use the folders (Recommended)" - criterion DATA-01
- Q21 Blocked requests (mid-build, S9): asked whether blocked requests get an empty 403, as first written, or fail as a network error, after a 403 scored 5% on superadblocktest.com against 12% with no blocker and 68% as a network error. Answer: "as long as the ads does not show on screen. It is fine" - criterion ADB-01 (network error, which shows the fewest ads)

## User Stories

### P1: Browse with tabs in a native window ⭐ MVP

**User Story**: As a user, I want to browse the web in tabs from a light native window so that browsing does not eat my RAM.

**Why P1**: Without browsing there is no browser.

**Acceptance Criteria**:

1. **TAB-01** WHEN the user starts the browser THEN the system SHALL open one window with one active tab loading `https://duckduckgo.com/` and the address bar focused.
2. **TAB-02** WHEN the user presses Ctrl+T or the new-tab button THEN the system SHALL insert a new tab directly after the active tab, make it active, load `https://duckduckgo.com/` in it, and focus the address bar.
3. **TAB-03** WHEN the user closes a tab with Ctrl+W, its close control, or a middle click on it THEN the system SHALL remove it and, if it was active, activate the tab to its right, or the tab to its left when it was the last one.
4. **TAB-04** IF the user closes the only remaining tab THEN the system SHALL close the window and exit.
5. **TAB-05** WHEN the user selects a tab (click, Ctrl+Tab, Ctrl+Shift+Tab, Ctrl+1…Ctrl+8, Ctrl+9 for the last) THEN the system SHALL show that tab's page, put its URL in the address bar, and enable Back and Forward only when that tab can go back or forward.
6. **TAB-06** WHEN a tab's document title changes THEN the system SHALL label the tab with the title cut to 30 characters plus "…" when longer, or with the URL's host when the title is empty.
7. **TAB-07** WHEN a page opens a new window (a `target="_blank"` link or `window.open`) THEN the system SHALL open the URL in a new tab directly after the opener and make it active.
8. **NAV-01** WHEN the user submits address-bar text that starts with `http://`, `https://`, `file://`, `about:` or `chrome-extension://` THEN the system SHALL navigate the active tab to it unchanged.
9. **NAV-02** WHEN the user submits address-bar text with no scheme and no spaces that is `localhost`, an IPv4 address, or contains a dot (each optionally followed by `:port` and a path) THEN the system SHALL navigate to it with `https://` prepended.
10. **NAV-03** WHEN the user submits any other non-empty address-bar text THEN the system SHALL navigate to `https://duckduckgo.com/?q=` followed by the trimmed text, percent-encoded.
11. **NAV-04** IF the submitted address-bar text is empty or only whitespace THEN the system SHALL leave the page unchanged.
12. **NAV-05** IF the submitted address-bar text starts with `javascript:` or `data:` THEN the system SHALL treat it as search text (NAV-03) and never run or load it.
13. **NAV-06** WHEN the user uses Back (button or Alt+Left), Forward (button or Alt+Right) or Reload (button, F5 or Ctrl+R) THEN the system SHALL go back, go forward, or reload the active tab.
14. **NAV-07** WHILE the active tab is loading the system SHALL show the reload control as Stop, and WHEN the user uses it THEN the system SHALL stop the load.
15. **NAV-08** WHEN the user presses Ctrl+L, F6 or Alt+D THEN the system SHALL focus the address bar and select its whole text.
16. **NAV-09** WHEN the active tab's URL changes THEN the system SHALL show the new URL in the address bar, unless the address bar has keyboard focus and its text was edited since it was focused.
17. **NAV-10** The system SHALL show internal pages in the address bar as `rusty://<page>`, and typing `rusty://<page>` SHALL open that internal page.

**Independent Test**: Launch, open three tabs, navigate each by URL, host and search text, close the middle one, and check which tab is active and what the address bar shows.

---

### P1: Low memory use ⭐ MVP

**User Story**: As a user with many tabs, I want background tabs to give their memory back so that the browser stays light.

**Why P1**: Q0 - it is the main idea of the browser.

**Acceptance Criteria**:

1. **MEM-01** The system SHALL host every tab, popup and internal page in one WebView2 environment with one user data folder, so the whole browser runs one WebView2 browser process.
2. **MEM-02** The system SHALL draw the tab strip, address bar and buttons with native Win32 controls and SHALL create no web view for its own UI.
3. **MEM-03** WHEN a tab has been hidden for the suspend time (default 5 minutes), is not playing audio and is not kept awake (MEM-10) THEN the system SHALL suspend it.
4. **MEM-04** WHEN a tab has been hidden for the discard time (default 15 minutes), is not playing audio and is not kept awake (MEM-10) THEN the system SHALL discard it: destroy its web view and keep only its URL, title and tab position.
5. **MEM-05** WHEN the user selects a discarded tab THEN the system SHALL create a new web view for it and load its last URL.
6. **MEM-06** WHILE a tab is playing audio the system SHALL neither suspend nor discard it, and its hidden time SHALL start again when the audio stops.
7. **MEM-07** WHEN the user selects a suspended tab THEN the system SHALL show it resumed, with its page state intact.
8. **MEM-08** WHEN the user opens `rusty://settings` THEN the system SHALL show the suspend time and the discard time in whole minutes, and WHEN the user saves new values THEN the system SHALL apply them to every tab at once and keep them across restarts.
9. **MEM-09** IF a submitted suspend or discard time is not a whole number from 0 to 1440 THEN the system SHALL keep the previous value and show "Enter a number of minutes from 0 to 1440 (0 = never)"; a value of 0 SHALL turn that step off.
10. **MEM-10** WHEN the user chooses "Keep this tab awake" on a tab's right-click menu THEN the system SHALL never suspend or discard that tab, show it as kept awake, and offer "Allow this tab to sleep" to undo it.

**Independent Test**: With a test clock, hide a tab past 5 and then 15 minutes and see it suspended, then discarded; select it and see the page reload at its URL; repeat with audio playing and see nothing happen; mark a tab "Keep this tab awake" and see it untouched; set the times to 1 and 2 minutes on `rusty://settings` and see them take effect.

---

### P1: Stay signed in to websites ⭐ MVP

**User Story**: As a user, I want my Gmail and Twitch logins to survive a restart so that I do not sign in every day.

**Why P1**: Q5 asked for it; a browser that forgets every login is unusable.

**Acceptance Criteria**:

1. **SESS-01** The system SHALL keep all browsing data in one WebView2 user data folder at `%LOCALAPPDATA%\RustyBrowser\Profile` and SHALL never delete or clear it on exit.
2. **SESS-02** WHEN a site has set a persistent cookie and the user restarts the browser THEN the system SHALL send that cookie on the next request to that site.

**Independent Test**: Visit a local test page that sets a cookie with a one-year expiry, restart the browser, and see the page report the cookie.

---

### P1: Install Chrome Web Store extensions ⭐ MVP

**User Story**: As a user, I want to install an extension from the Chrome Web Store so that I can use the plugins I already know.

**Why P1**: The user's goal names it.

**Acceptance Criteria**:

1. **EXT-01** WHILE the active tab shows a Chrome Web Store detail page (`https://chromewebstore.google.com/detail/<slug>/<id>` or `…/detail/<id>`) the system SHALL offer "Add to Rusty Browser" in the Extensions menu, and WHEN the user chooses it THEN the system SHALL install that extension.
2. **EXT-02** WHEN the user chooses "Install from Chrome Web Store…" and submits a store URL (the forms in EXT-01 or legacy `https://chrome.google.com/webstore/detail/<slug>/<id>`, with or without a query string) or a bare 32-letter ID made of `a`–`p` THEN the system SHALL install the extension with that ID.
3. **EXT-03** IF the submitted text is neither a store URL nor a valid ID THEN the system SHALL show "Not a Chrome Web Store extension link or ID" and download nothing.
4. **EXT-04** WHEN an install starts THEN the system SHALL download the package from `https://clients2.google.com/service/update2/crx` with `response=redirect`, `acceptformat=crx2,crx3`, the installed WebView2 runtime version as `prodversion`, and `x=id%3D<ID>%26uc`.
5. **EXT-05** IF the downloaded file does not start with `Cr24` followed by version 3 THEN the system SHALL refuse it with "Not a valid extension package (CRX3 required)" and install nothing.
6. **EXT-06** IF any RSA-SHA256 or ECDSA-P256-SHA256 proof in the CRX3 header fails to verify over the signed data and archive THEN the system SHALL refuse the package with "Signature check failed" and write nothing to the extensions folder.
7. **EXT-07** IF no proof's public key derives the requested extension ID, or the signed header's ID differs from it, THEN the system SHALL refuse the package with "Extension ID does not match its signing key".
8. **EXT-08** WHEN a package verifies THEN the system SHALL extract it to `%LOCALAPPDATA%\RustyBrowser\Extensions\<id>`, remove its `_metadata` folder, set the manifest `"key"` to the developer public key, and add it to the WebView2 profile, so the installed extension's ID equals its store ID.
9. **EXT-09** IF the archive holds an entry whose path escapes the extension folder, or its entries add up to more than 512 MiB uncompressed, THEN the system SHALL refuse it with "Unsafe extension archive" and leave no files behind.
10. **EXT-10** IF the download fails (network error, timeout after 60 seconds, an HTTP status other than 200, or a package larger than 256 MiB) THEN the system SHALL show "Download failed: <reason>" with the status or error ("package larger than 256 MiB" for the size limit), and install nothing.
11. **EXT-11** WHEN an install succeeds THEN the system SHALL show "<name> <version> installed", with `__MSG_…__` names resolved from the default locale, and the extension SHALL run in every open tab without a restart.
12. **EXT-12** WHEN the user installs an extension ID that is already installed THEN the system SHALL replace its files with the downloaded version and keep its ID and enabled state.
13. **EXT-13** WHILE an install is downloading the browser SHALL keep responding to input, and IF the user starts an install of the same ID again THEN the system SHALL show "Already installing" and start no second download.
14. **EXT-14** IF WebView2 rejects the extracted extension THEN the system SHALL show "The engine refused this extension: <error>" and delete the extracted folder.

**Independent Test**: Open uBlock Origin Lite's store page, choose "Add to Rusty Browser", and see it installed with ID `ddkjiahejlhfcafbddmgiahcphecmpfh`; feed a CRX with one flipped archive byte and see "Signature check failed".

---

### P1: Manage installed extensions ⭐ MVP

**User Story**: As a user, I want to see, disable and remove my extensions so that I stay in control of them.

**Why P1**: Q3 selected it.

**Acceptance Criteria**:

1. **EXTM-01** WHEN the user opens `rusty://extensions` (from the Extensions menu, "Manage extensions") THEN the system SHALL list each installed extension with its name, version, ID and enabled state, sorted by name, and SHALL leave out Microsoft component extensions the user did not install.
2. **EXTM-02** WHEN no extension is installed THEN the page SHALL show "No extensions installed yet" and how to install one from the Chrome Web Store.
3. **EXTM-03** WHEN the user switches an extension off or on THEN the system SHALL disable or enable it in every tab at once, and the state SHALL still hold after a restart.
4. **EXTM-04** WHEN the user removes an extension and confirms "Remove <name>?" THEN the system SHALL remove it from the WebView2 profile, delete its folder, and drop it from the list; cancelling SHALL change nothing.

**Independent Test**: Install two extensions, disable one and restart, then remove the other; check the list and the extensions folder after each step.

---

### P1: Open extension popups ⭐ MVP

**User Story**: As a user, I want to click an extension's toolbar entry and get its popup so that extensions with popup UIs are usable.

**Why P1**: Q11; most popular extensions are driven from their popup.

**Acceptance Criteria**:

1. **EXTP-01** WHEN the user clicks the Extensions toolbar button THEN the system SHALL show a menu with each enabled extension, then "Install from Chrome Web Store…", "Manage extensions", and "Add to Rusty Browser" when EXT-01 applies.
2. **EXTP-02** WHEN the user chooses an extension that declares `action.default_popup` (or `browser_action.default_popup`) THEN the system SHALL open `chrome-extension://<id>/<popup>` in a borderless window below the Extensions button, sized to the page content within 25×25 and 800×600 pixels.
3. **EXTP-03** WHEN the popup loses focus or the user presses Esc in it THEN the system SHALL close the popup and destroy its web view.
4. **EXTP-04** WHEN the user chooses an extension with no popup THEN the system SHALL open its options page (`options_ui.page` or `options_page`) in a new tab, and IF it has neither THEN the menu item SHALL be disabled.

**Independent Test**: With uBlock Origin Lite installed, open a site, choose it from the Extensions menu, see its popup, click outside, and see the popup gone.

---

### P1: History and bookmarks ⭐ MVP

**User Story**: As a user, I want to find pages I visited or saved so that I can get back to them.

**Why P1**: Q3 selected it.

**Acceptance Criteria**:

1. **HIST-01** WHEN a top-level navigation to an `http` or `https` URL finishes THEN the system SHALL record the URL, the page title and the visit time in history.
2. **HIST-02** WHEN a URL already in history is visited again THEN the system SHALL update its title, last-visit time and visit count instead of adding a second entry.
3. **HIST-03** WHEN history holds more than 10,000 entries THEN the system SHALL drop the entries with the oldest last visit until 10,000 remain.
4. **HIST-04** WHEN the user opens `rusty://history` (Ctrl+H) THEN the system SHALL list entries by last visit, newest first, and WHEN the user types in its search box THEN SHALL show only entries whose title or URL contains the text, case-insensitively.
5. **HIST-05** WHEN the user chooses "Clear history" and confirms THEN the system SHALL delete every entry; cancelling SHALL change nothing.
6. **HIST-06** WHEN history is empty, or the search matches nothing, THEN the page SHALL show "No history yet" or "No matches".
7. **HIST-07** The system SHALL not record internal `rusty://` pages, `chrome-extension://` pages, `about:` pages or failed navigations in history.
8. **BOOK-01** WHEN the user activates the star button or presses Ctrl+D on a page that is not bookmarked THEN the system SHALL bookmark its URL and title and show the star filled.
9. **BOOK-02** WHEN the user activates the star or Ctrl+D on a bookmarked page THEN the system SHALL remove that bookmark and show the star empty.
10. **BOOK-03** The system SHALL keep at most one bookmark per URL.
11. **BOOK-04** WHEN the user opens `rusty://bookmarks` (Ctrl+Shift+O) THEN the system SHALL list bookmarks newest first, open one in the current tab on click, and delete one with its delete control.
12. **BOOK-05** WHEN there are no bookmarks THEN the page SHALL show "No bookmarks yet - use the star in the toolbar".

**Independent Test**: Visit three pages, revisit one, bookmark two, restart, and check both pages' contents, order and search.

---

### P1: Native ad blocking ⭐ MVP

**User Story**: As a user, I want ads and trackers blocked without an extension so that pages load faster and use less memory.

**Why P1**: Q7 asked for Brave's adblock-rust; native blocking replaces a memory-heavy blocking extension.

**Acceptance Criteria**:

1. **ADB-01** WHEN a page, frame, service worker or shared worker requests a URL that the loaded filter lists block with no matching exception THEN the system SHALL make the request fail as a network error (so `fetch` rejects and the element's `error` event fires), without contacting the server.
2. **ADB-02** WHEN a document's navigation completes THEN the system SHALL inject a stylesheet with `display: none !important` for the hostname-specific hide selectors adblock-rust returns for that URL.
3. **ADB-03** WHEN the browser starts with no cached filter engine THEN the system SHALL download EasyList (`https://easylist.to/easylist/easylist.txt`) and EasyPrivacy (`https://easylist.to/easylist/easyprivacy.txt`) in the background, build the engine, and save it to disk.
4. **ADB-04** WHEN the browser starts and the lists were last fetched more than 7 days earlier THEN the system SHALL re-fetch them in the background with `If-None-Match` set to the stored ETag, and rebuild the engine only for a 200 response.
5. **ADB-05** WHEN a cached engine exists for the running adblock-rust version THEN the system SHALL load it at startup without parsing list text, and IF it fails to load THEN the system SHALL rebuild it from the stored list text.
6. **ADB-06** IF a filter-list download fails (including a list larger than 16 MiB) THEN the system SHALL keep using the cached engine, show "Ad blocker: filter lists unavailable" when none exists, and try again at the next start.
7. **ADB-07** WHILE no engine is loaded the system SHALL let every request through.

**Independent Test**: Load a local page that requests `/ads/banner.js` with a list containing `/ads/*`; see the request fail as a network error and not reach the server; see a `##.ad-box` element hidden on that host.

---

### P1: Privacy, safety and data integrity ⭐ MVP

**User Story**: As a user, I want the browser to keep my data to itself and never corrupt it so that I can trust it.

**Why P1**: N1-N4.

**Acceptance Criteria**:

1. **SEC-01** IF a message reaches the browser's privileged command channel from a page whose origin is not the internal page origin THEN the system SHALL ignore it and log a warning naming the origin.
2. **SEC-02** The system SHALL serve internal pages with `Content-Security-Policy: frame-ancestors 'none'; default-src 'self'` so no website can frame them.
3. **PRIV-01** The system SHALL make no network request of its own other than the extension downloads the user starts (EXT-04) and the filter-list downloads (ADB-03, ADB-04), and SHALL send no telemetry.
4. **PRIV-02** The system SHALL send its own downloads with no cookies and with `User-Agent: RustyBrowser/<version>`.
5. **DATA-01** The system SHALL save history, bookmarks, settings and the ad-block list state by writing a temporary file in the same folder, flushing it to disk, and renaming it over the old file, so a crash at any point leaves either the complete old file or the complete new one.
6. **DATA-02** IF a data file cannot be parsed at startup THEN the system SHALL rename it to `<name>.corrupt-<unix-time>`, start that store empty, and show "<store> was damaged and has been reset; the old file was kept".
7. **DATA-03** The system SHALL extract an extension to a temporary folder and move it into place only after extraction completes, so a failed install leaves no partial extension folder.
8. **DATA-04** IF saving a store fails (for example a full disk or a locked file) THEN the system SHALL keep the change in memory, retry the save every 15 seconds and on close, and show "<store> could not be saved; retrying".
9. **OBS-01** The system SHALL write warnings and errors to `%LOCALAPPDATA%\RustyBrowser\logs\rusty.log` and SHALL log page URLs only at debug level, which is off unless `RUST_LOG` enables it.

**Independent Test**: Kill the process during a bookmark save loop and restart: the bookmarks file parses. Post a privileged command from a normal website and see it ignored. Run with a network monitor and see only page traffic, the store download and easylist.to.

---

### P1: Pause ad blocking on a site ⭐ MVP

**User Story**: As a user, I want to turn the ad blocker off for one site that breaks so that I can still use it.

**Why P1**: Q15 included it.

**Acceptance Criteria**:

1. **ADB-08** WHEN the user activates the shield button on a page THEN the system SHALL stop blocking requests and cosmetic rules for pages of that host, show the shield as off, and reload the tab.
2. **ADB-09** WHEN the user activates the shield button on a host where blocking is paused THEN the system SHALL resume blocking for that host, show the shield as on, and reload the tab.
3. **ADB-10** The system SHALL keep the set of paused hosts across restarts.

**Independent Test**: Pause blocking on the local test host, see `/ads/banner.js` reach the server, restart, and see it still paused.

---

## Sources

- The user's goal: "Following proper software engineering practises, i need you to build an web browser in RUST. The browser must also be possible to install chrome web store plugins, if possible" - the whole feature.
- Q0-Q12 under `## Answers`.
- 2026-12-27 spike (scratchpad, throwaway): wry 0.58.2 + webview2-com 0.39.1 against WebView2 159, loading uBlock Origin Lite from its store CRX.
