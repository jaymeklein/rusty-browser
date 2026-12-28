# Filter lists verification

verified_sha: 9cc14b9304f63ed4c81229f224c6a93e55bdba3e
fix_pass_sha: 7ed4d2bcb15ea09e32273bfbea65633632ff1806
**Verdict**: FAIL
**Proofs**: `proofs.md` at b99033a
**Verifier**: independent sub-agent (author != verifier)

## Findings

| Finding | Probe | Fix | Closed |
| --- | --- | --- | --- |
| A host's scriptlets and site hiding run on every host of an entity that shares its name: the entity key `name.*` takes the engine's answer for `https://name.com/`, which includes `name.com`'s own host rules (FLT-17 "SHALL run no scriptlet in documents on other hosts"; FLT-18/ADB-02 site hiding) | Default rules `example.com##+js(set-constant, onlyCom, true)`, `example.*##.entity-ad`, `example.com##.com-only` through `AdBlocker::from_default_rules`, `companion::keys/generic/files` at HEAD. `s/setConstant.js` table: `{"example.com":[["onlyCom","true"]],"example.*":[["onlyCom","true"]]}`, with an entry globbed `*://example.*/*`; `data.json` `"example.*":{"s":[".com-only",".entity-ad"]}`. Running the file under Node with `self.origin` `https://example.org` called `setConstant("onlyCom","true")` (expected nothing; `https://other.net` ran nothing). Real lists hit this with `google.*`, `youtube.*`, `amazon.*` keys beside `google.com##+js(...)` rules | Make an entity key's answer hold only the rules written for `name.*` (for example, query a host no list names, such as `https://name.<unused-suffix>/`, or subtract the `name.com` host-only rules), so `name.com`'s host rules stay on the `name.com` key; turn the probe into a FLT-17 test || 7ed4d2b: entity keys are queried on `name.invalid`; test flt_17_flt_18_an_entity_key_carries_only_its_own_rules_not_its_com_hosts |

## Notes

- N3: a list the user adds can name a stand-in as a scriptlet (`##+js(noop.js)`): stand-ins carry the default permission, so adblock-rust assembles it as a template-style script. It does not reach pages: `companion::calls` only reads `fn(args)` calls with a plain identifier and the library lookup only finds `function <name>(` resources. Cleared by reading, not probed. Giving stand-ins a permission bit only for redirects is not possible in adblock-rust (a customized permission blocks redirects), so the `calls` filter is the guard worth a test.
- A user list's `$redirect=` rule can answer any script request with a uBlock Origin stand-in, which then runs in the page. The code is uBO's (N6 holds) and FLT-13 names only scriptlet rules, so not a finding; worth a sentence in the spec.
- FLT-20: the pause is per exact host for network blocking (`paused_for`) but the companion's `exclude_matches` also cover every subdomain (`*://*.{h}/*`), so pausing `example.com` stops hiding and scriptlets on `sub.example.com` while its requests stay blocked. Cross-site frames on a paused page keep hiding and scriptlets while their requests are unblocked (network uses the top-level URL).
- FLT-20 after a refused update: `generate_companion` writes `companion-paused.json` before the profile takes the generation. When `Added(Err)` deletes the new folder and restores the old one, the saved paused set already matches, so later refreshes see nothing stale and the restored (unpaused) generation stays until the engine or resources change. The restore itself (re-adding the previous folder, NOT_UPDATED status) behaves as specified.
- `companion_added` takes whichever generation is `pending` when an `Added` arrives; if a second job's generation is sent before the first `Added` comes back, a refusal of the first deletes the second's folder. The tab reload of a shield toggle also fires before the restored old generation is added back.
- FLT-10: `fetched_at` is only recorded when no list failed. One permanently broken list (a 404) makes every start and every hourly tick re-check all enabled lists (conditional requests to allowed URLs, so N1 holds), and the uBlock Origin copy is then never updated once one exists (`refresh_all` needs a complete check).
- Generic hiding joins selectors into one stylesheet; a selector holding `/*` (not refused by `safe_selector`) would comment out the rules after it. It can only hide less, never do more than hide.
- `generichide_hosts` reads only `@@||host^$generichide`-shaped exceptions (and `domain=`); other shapes (`@@||host/path$ghide`, `@@|https://host/$ghide`) leave generic hiding on.
- Downloads follow HTTP redirects (ureq default), so a list URL that redirects reaches another host; this predates the feature.
