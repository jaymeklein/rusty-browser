# Ad noise verification

verified_sha: 6fb9116d61b02e1e1fd220b6afb87991953ff5ec
**Verdict**: FAIL
**Proofs**: `proofs.md` at 80dd439
**Verifier**: independent sub-agent (author != verifier)

## Findings

| Finding | Probe | Fix | Closed |
| --- | --- | --- | --- |
| NOISE-15: a revisit that finds ads, then is cut short by closing, no longer leaves its page due. `Vault::record` stamps `pages[page] = now` for every page with a new ad, and that includes the page being revisited. The stamp is flushed on the next Tick, before the S seconds are up. This is the plan review's R2 Blocker: design.md says it was fixed, but the code was never changed. | `browser-core` unit probe on a copy of the tree. Ad on `https://a.example/`, 8 days pass, Tick, `Public{ok}` (revisit view open). 5 s later the revisit posts the same ad, which is recorded again since it is more than 24 h old. 15 s later, Tick. The saved `vault.json` has `pages = {"https://a.example/": <revisit time + 5 s>}`. On a new controller loaded from that file, 8 days + 20 s later, Tick gives `public_checks = []`, where `["https://a.example/"]` was expected. The NOISE-15 test passes only because its revisit records no ad. | While a revisit of `page` is open, have `record` (or the `AdsFound` handler) leave `pages[page]` alone for that page. Only `revisited()` stamps it, when the revisit completes | b76e25b |
| NOISE-03 / NOISE-10: a failed click attempt moves the ad to the end of `Vault.ads` (`clicked`, `Failed` arm: `remove` then `push`). After that the vector is no longer in found order. The cap then drops a newer ad in place of the oldest, and `rusty://vault`, which lists newest first by reversing the vector, shows the older ad above the newer one. | `browser-core` unit probe. Ad `old` found at t, ad `new` at t+1 s, one `Clicked{old, Failed("timeout")}`. The vault order becomes `[new, old]`. The getVault rows come back `old` (foundAt t) first, then `new` (t+1 s). Then 999 more ads are recorded: `len=1000 old_kept=true new_kept=false`. The newer ad was dropped, not the oldest. | Keep `ads` in found order. Choose the retry by another rule, for example an attempt count or a "not before" time in `next_click`, and do not reorder the vector. Or have `drop_oldest` and the listing use `found_at` | b76e25b |

## Notes

- NOISE-08 / N1: `noise::local_ip` misses some IPv6 special-purpose ranges, so `click_url_ok` returns true for them. The ranges are IPv4-compatible `::a.b.c.d` (for example `http://[::127.0.0.1]/` and `[::192.168.1.1]`), 6to4 `2002::/16` that wraps a local IPv4 (`[2002:7f00:1::1]`), the discard prefix `100::/64` and `2001::/23`. A local probe on this machine, with a listener on `127.0.0.1` and Node connecting, found that `::7f00:1` and `2002:7f00:1::1` time out and only `::ffff:7f00:1` connects (that one is refused). So no probe showed a click reaching a local service. Consider still treating them as reserved, by converting with `Ipv6Addr::to_ipv4()` and listing `2002::/16`, `100::/64` and `2001::/23`.
- N1: a revisit's local-address check runs once, on the page URL, before the view is created. The hidden web view then follows HTTP or script redirects, and loads subresources, with no NOISE-08 check. A public page that redirects to a private address would be loaded. No probe was run, because it needs a public name that resolves to a local test server inside WebView2.
- N2: the loopback channel answers any local connection with `404`, so a page could find its port by timing. The secret still keeps out forged posts, as NOISE-04 requires.
- NOISE-18: "no web view yet" (a click before the first tab has made cookie access) counts as a failed attempt.
- `parse_set_cookie` turns `Max-Age<=0` into `expires = 0.0`. Whether WebView2 then deletes the cookie or rejects it was not checked.
- The NOISE-15 test records no ad during the revisit, so it does not cover the first finding.
