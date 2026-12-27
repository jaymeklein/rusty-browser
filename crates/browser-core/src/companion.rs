//! The extension the ad blocker generates from its lists, so scriptlets and hiding reach pages
//! as content scripts that pages cannot see (FLT-13, FLT-17, FLT-19, FLT-21).
//!
//! Chromium injects a content script only into the hosts its entry names, before the page's
//! own scripts; its CSS never appears in `document.styleSheets`; and a script in the page's
//! world wrapped in one function leaves no global behind.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use base64::Engine as _;
use serde_json::json;

/// The extension's name; it is never listed (FLT-21).
pub const NAME: &str = "Rusty ad blocker";

/// The manifest key that pins the extension's ID. Only the public half exists: an unpacked
/// extension is never signed, so no private key is needed or kept.
pub const PUBLIC_KEY: &str = "MIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8AMIIBCgKCAQEAtRitio0qWbMjzz8QngKENDQbVFFzyS4IvqwvPIfWWaii8rY478d3+F1LeD8Vz4SnwVHSo2CnnCfdiVsiMFmq3yzhfOxgfbyNd8Uc+bWyGgitDFBYltNJHt8tVdCMoK3fHl/S13vdWSAYLUvp+8fwwtf5ZylelylGJB0An7wfGX75jpQRPPUg/DNZU0aDyQAAXh84nyv2edwOjh98a09SMvk8ldT2Jnf8Y19pkdm+Df5WoYLFkpmFQIifRmc1y//LLpiFfTxSfr+Nf3VeHFuAeHCIj/rslwpttndb24kmmYwbmpMGtZ/3MYZzyxjHQPouLCpiqgrttWir5o7XxP2vWwIDAQAB";

/// The message shown when a new generation is refused and the previous one is put back.
pub const NOT_UPDATED: &str = "Ad blocker: page protection could not be updated";

/// The extension's ID.
pub fn id() -> crx::ExtensionId {
    let der = base64::engine::general_purpose::STANDARD
        .decode(PUBLIC_KEY)
        .unwrap_or_default();
    crx::ExtensionId::from_public_key(&der)
}

/// Whether a hiding selector may go into a stylesheet: nothing that could end the rule, open
/// another, load a resource or escape (FLT-13, N3).
pub fn safe_selector(selector: &str) -> bool {
    let lower = selector.to_ascii_lowercase();
    !selector.trim().is_empty()
        && !selector
            .chars()
            .any(|c| matches!(c, '{' | '}' | ';' | '@' | '\\' | '"' | '\'' | '<'))
        && !lower.contains("url(")
        && !lower.contains("image-set(")
}

/// A host a list's cosmetic rules name: a hostname, or an entity `name.*` that stands for the
/// name under any public suffix.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Key {
    Host(String),
    Entity(String),
}

impl Key {
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim().trim_start_matches('~').to_ascii_lowercase();
        let valid = |name: &str| {
            !name.is_empty()
                && name.split('.').all(|l| {
                    !l.is_empty()
                        && l.bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
                })
        };
        if let Some(name) = text.strip_suffix(".*") {
            return valid(name).then(|| Key::Entity(name.to_owned()));
        }
        (valid(&text) && text.contains('.')).then_some(Key::Host(text))
    }

    /// The URL whose cosmetic resources are this key's complete answer.
    fn url(&self) -> String {
        match self {
            Key::Host(h) => format!("https://{h}/"),
            Key::Entity(n) => format!("https://{n}.com/"),
        }
    }

    /// Whether this key covers `other`: the same key, or a host under it.
    fn covers(&self, other: &Key) -> bool {
        match other {
            Key::Host(h) => self.covers_host(h),
            Key::Entity(_) => self == other,
        }
    }

    /// The patterns that keep an entry off this key's hosts: `(exclude_matches,
    /// exclude_globs)`.
    fn excluded(&self) -> (Vec<String>, Vec<String>) {
        match self {
            Key::Host(h) => (vec![format!("*://*.{h}/*")], vec![]),
            Key::Entity(n) => (
                vec![],
                vec![format!("*://{n}.*/*"), format!("*://*.{n}.*/*")],
            ),
        }
    }

    /// An entry that runs on this key's hosts.
    fn entry(&self) -> serde_json::Value {
        match self {
            Key::Host(h) => json!({ "matches": [format!("*://*.{h}/*")] }),
            Key::Entity(n) => json!({
                "matches": ["<all_urls>"],
                "include_globs": [format!("*://{n}.*/*"), format!("*://*.{n}.*/*")],
            }),
        }
    }

    /// Whether `host` is this key's host or one of its subdomains.
    fn covers_host(&self, host: &str) -> bool {
        match self {
            Key::Host(h) => host == h || host.ends_with(&format!(".{h}")),
            Key::Entity(n) => {
                host.starts_with(&format!("{n}.")) || host.contains(&format!(".{n}."))
            }
        }
    }
}

/// Where a cosmetic rule's host list ends: the first `#` that starts `##`, `#@#`, `#?#`,
/// `#$#` or `#%#`.
fn marker(line: &str) -> Option<usize> {
    let bytes = line.as_bytes();
    (0..bytes.len()).find(|&i| {
        bytes[i] == b'#' && matches!(bytes.get(i + 1), Some(b'#' | b'@' | b'?' | b'$' | b'%'))
    })
}

/// The hosts that the lists' cosmetic rules name, negations included (a `~host` gets its own
/// entry, whose code lacks the negated rule).
pub fn keys<'a>(texts: impl IntoIterator<Item = &'a str>) -> BTreeSet<Key> {
    let mut out = BTreeSet::new();
    for text in texts {
        for line in text.lines() {
            let line = line.trim();
            if line.starts_with('!') || line.starts_with('[') {
                continue;
            }
            let Some(i) = marker(line).filter(|&i| i > 0) else {
                continue;
            };
            out.extend(line[..i].split(',').filter_map(Key::parse));
        }
    }
    out
}

/// One host's code: its scriptlets and its hiding selectors.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HostCode {
    pub script: String,
    pub selectors: Vec<String>,
    /// The selectors a `#@#` rule excepts on this host, generic ones included.
    pub exceptions: Vec<String>,
    /// Whether a `$generichide` exception turns generic hiding off on this host.
    pub generichide: bool,
}

/// Generic hiding gathered from the lists' text (FLT-18).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Generic {
    /// Host-less `##` selectors plain CSS can express, minus host-less `#@#` exceptions,
    /// sorted and safe.
    pub selectors: Vec<String>,
    /// Generic selectors a `~host##sel` rule leaves out on that host.
    pub not_on: BTreeMap<Key, BTreeSet<String>>,
    /// Hosts a `$generichide` (`$ghide`, `$elemhide`, `$ehide`) exception names; the engine
    /// confirms each through `HostCode::generichide`.
    pub generichide: BTreeSet<Key>,
}

/// Selectors per generic stylesheet.
const CHUNK: usize = 500;

/// The generic hiding the lists' text holds.
pub fn generic<'a>(texts: impl IntoIterator<Item = &'a str>) -> Generic {
    use ::adblock::filters::cosmetic::{CosmeticFilter, CosmeticFilterMask};
    let mut hide = BTreeSet::new();
    let mut except = BTreeSet::new();
    let mut out = Generic::default();
    for text in texts {
        for line in text.lines() {
            let line = line.trim();
            if line.starts_with('!') || line.starts_with('[') || line.is_empty() {
                continue;
            }
            if line.starts_with("@@") {
                out.generichide.extend(generichide_hosts(line));
                continue;
            }
            // The parser refuses a host-less exception; it is read here.
            if let Some(selector) = line.strip_prefix("#@#") {
                if plain(selector) {
                    except.insert(selector.to_owned());
                }
                continue;
            }
            let Some(i) = marker(line) else { continue };
            let Ok(filter) = CosmeticFilter::parse(line, false, Default::default()) else {
                continue;
            };
            if filter.hostnames.is_some()
                || filter.entities.is_some()
                || filter.action.is_some()
                || filter.mask.contains(CosmeticFilterMask::SCRIPT_INJECT)
            {
                continue;
            }
            let Some(selector) = filter.plain_css_selector() else {
                continue;
            };
            if !plain(selector) || filter.mask.contains(CosmeticFilterMask::UNHIDE) {
                continue;
            }
            hide.insert(selector.to_owned());
            for key in line[..i].split(',').filter(|p| p.starts_with('~')) {
                if let Some(key) = Key::parse(key) {
                    out.not_on
                        .entry(key)
                        .or_default()
                        .insert(selector.to_owned());
                }
            }
        }
    }
    out.selectors = hide.difference(&except).cloned().collect();
    out
}

/// uBlock Origin's procedural operators, which CSS cannot express.
const PROCEDURAL: [&str; 20] = [
    ":has-text(",
    ":-abp-",
    ":contains(",
    ":matches-css",
    ":matches-attr(",
    ":matches-path(",
    ":matches-prop(",
    ":matches-media(",
    ":min-text-length(",
    ":others(",
    ":upward(",
    ":watch-attr(",
    ":xpath(",
    ":remove(",
    ":remove-attr(",
    ":remove-class(",
    ":style(",
    ":if(",
    ":if-not(",
    ":nth-ancestor(",
];

/// A selector a stylesheet can carry: safe, and no procedural operator.
fn plain(selector: &str) -> bool {
    safe_selector(selector) && !PROCEDURAL.iter().any(|p| selector.contains(p))
}

/// The hosts a network exception turns generic hiding off for: `@@||host^$generichide` and
/// the hosts of its `domain=` option. Other shapes (paths, no host) name none.
fn generichide_hosts(line: &str) -> Vec<Key> {
    let Some((pattern, options)) = line[2..].rsplit_once('$') else {
        return Vec::new();
    };
    let options: Vec<&str> = options.split(',').map(str::trim).collect();
    let hides = options
        .iter()
        .any(|o| matches!(*o, "generichide" | "ghide" | "elemhide" | "ehide"));
    if !hides {
        return Vec::new();
    }
    let mut out = Vec::new();
    if let Some(host) = pattern.strip_prefix("||").and_then(|p| p.strip_suffix('^')) {
        out.extend(Key::parse(host));
    }
    for option in options {
        if let Some(domains) = option.strip_prefix("domain=") {
            out.extend(
                domains
                    .split('|')
                    .filter(|d| !d.starts_with('~'))
                    .filter_map(Key::parse),
            );
        }
    }
    out
}

fn short_hash(bytes: &[u8]) -> String {
    use sha2::Digest as _;
    let digest = sha2::Sha256::digest(bytes);
    digest[..8].iter().map(|b| format!("{b:02x}")).collect()
}

/// Each selector as its own rule, so one the engine cannot parse costs only itself.
fn stylesheet(selectors: &[String]) -> String {
    let mut out = String::new();
    for s in selectors {
        out.push_str(s);
        out.push_str(" { display: none !important; }\n");
    }
    out
}

/// What a generation needs.
pub struct Input<'a> {
    pub keys: &'a BTreeSet<Key>,
    /// A key's code, from the engine's answer for its URL.
    pub code: &'a dyn Fn(&str) -> HostCode,
    /// Hosts where the user paused the ad blocker (FLT-20).
    pub paused: &'a BTreeSet<String>,
    /// Generic hiding (FLT-18).
    pub generic: &'a Generic,
}

impl std::fmt::Debug for Input<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Input")
            .field("keys", &self.keys.len())
            .field("paused", self.paused)
            .finish_non_exhaustive()
    }
}

/// The manifest and files of one generation, by path.
pub fn files(input: &Input<'_>, generation: u32) -> BTreeMap<String, Vec<u8>> {
    let mut files = BTreeMap::new();
    let generic: BTreeSet<&str> = input.generic.selectors.iter().map(String::as_str).collect();
    let mut code: BTreeMap<&Key, HostCode> = BTreeMap::new();
    for key in input.keys {
        let mut c = (input.code)(&key.url());
        // Generic selectors come from the generic stylesheets, once for every host.
        c.selectors
            .retain(|s| safe_selector(s) && !generic.contains(s.as_str()));
        c.selectors.sort();
        c.selectors.dedup();
        code.insert(key, c);
    }
    let paused: Vec<String> = input
        .paused
        .iter()
        .flat_map(|h| [format!("*://{h}/*"), format!("*://*.{h}/*")])
        .collect();
    let mut entries = Vec::new();
    for (key, c) in &code {
        if c.script.trim().is_empty() && c.selectors.is_empty() {
            continue;
        }
        // Every more specific key runs its own complete answer, so this entry stays out of it.
        let mut exclude: Vec<String> = Vec::new();
        let mut exclude_globs: Vec<String> = Vec::new();
        for other in input.keys {
            let narrower = match (key, other) {
                (Key::Host(h), Key::Host(o)) => o != h && o.ends_with(&format!(".{h}")),
                (Key::Entity(_), Key::Host(o)) => key.covers_host(o),
                (Key::Host(_), Key::Entity(_)) | (Key::Entity(_), Key::Entity(_)) => false,
            };
            if !narrower {
                continue;
            }
            let Key::Host(o) = other else { continue };
            match key {
                Key::Host(_) => exclude.push(format!("*://*.{o}/*")),
                Key::Entity(_) => {
                    exclude_globs.push(format!("*://{o}/*"));
                    exclude_globs.push(format!("*://*.{o}/*"));
                }
            }
        }
        exclude.extend(paused.iter().cloned());
        let mut entry = match key {
            Key::Host(h) => json!({ "matches": [format!("*://*.{h}/*")] }),
            Key::Entity(n) => json!({
                "matches": ["<all_urls>"],
                "include_globs": [format!("*://{n}.*/*"), format!("*://*.{n}.*/*")],
            }),
        };
        if !exclude.is_empty() {
            entry["exclude_matches"] = json!(exclude);
        }
        if !exclude_globs.is_empty() {
            entry["exclude_globs"] = json!(exclude_globs);
        }
        entry["run_at"] = json!("document_start");
        entry["all_frames"] = json!(true);
        entry["match_origin_as_fallback"] = json!(true);
        if !c.selectors.is_empty() {
            let css = stylesheet(&c.selectors).into_bytes();
            let path = format!("h/{}.css", short_hash(&css));
            entry["css"] = json!([path]);
            files.insert(path, css);
        }
        if !c.script.trim().is_empty() {
            // One function: nothing the scriptlets declare becomes a global (FLT-19).
            let js = format!("(() => {{\n{}\n}})();\n", c.script).into_bytes();
            let path = format!("s/{}.js", short_hash(&js));
            entry["js"] = json!([path]);
            entry["world"] = json!("MAIN");
            files.insert(path, js);
        }
        entries.push(entry);
    }
    generic_entries(input, &generic, &paused, &mut entries, &mut files);
    let manifest = json!({
        "manifest_version": 3,
        "name": NAME,
        "version": format!("1.{}.{}", generation / 65_536, generation % 65_536),
        "key": PUBLIC_KEY,
        "content_scripts": entries,
    });
    files.insert(
        "manifest.json".into(),
        serde_json::to_vec_pretty(&manifest).unwrap_or_default(),
    );
    files
}

/// The generic stylesheets: every host gets them except paused and generichide hosts, and a
/// host with excepted selectors gets copies of the affected chunks without them (FLT-18).
fn generic_entries(
    input: &Input<'_>,
    generic: &BTreeSet<&str>,
    paused: &[String],
    entries: &mut Vec<serde_json::Value>,
    files: &mut BTreeMap<String, Vec<u8>>,
) {
    if generic.is_empty() {
        return;
    }
    // Every key that may change generic hiding, with its engine answer.
    let candidates: BTreeSet<&Key> = input
        .keys
        .iter()
        .chain(input.generic.not_on.keys())
        .chain(input.generic.generichide.iter())
        .collect();
    let mut off: BTreeSet<&Key> = BTreeSet::new();
    let mut excepted: BTreeMap<&Key, BTreeSet<&str>> = BTreeMap::new();
    for key in candidates {
        let c = (input.code)(&key.url());
        if c.generichide {
            off.insert(key);
            continue;
        }
        let mut set: BTreeSet<&str> = BTreeSet::new();
        for s in &c.exceptions {
            if let Some(g) = generic.get(s.as_str()) {
                set.insert(g);
            }
        }
        // `~host##sel` also leaves `sel` out on the host's subdomains.
        for (negated, sels) in &input.generic.not_on {
            if negated.covers(key) {
                set.extend(sels.iter().filter_map(|s| generic.get(s.as_str()).copied()));
            }
        }
        if !set.is_empty() {
            excepted.insert(key, set);
        }
    }
    let all: Vec<&str> = generic.iter().copied().collect();
    let with =
        |entry: &mut serde_json::Value, exclude: Vec<String>, globs: Vec<String>, css: &str| {
            if !exclude.is_empty() {
                entry["exclude_matches"] = json!(exclude);
            }
            if !globs.is_empty() {
                entry["exclude_globs"] = json!(globs);
            }
            entry["run_at"] = json!("document_start");
            entry["all_frames"] = json!(true);
            entry["match_origin_as_fallback"] = json!(true);
            entry["css"] = json!([css]);
        };
    for (i, chunk) in all.chunks(CHUNK).enumerate() {
        let chunk_set: BTreeSet<&str> = chunk.iter().copied().collect();
        let touching: Vec<&Key> = excepted
            .iter()
            .filter(|(_, set)| !set.is_disjoint(&chunk_set))
            .map(|(k, _)| *k)
            .collect();
        let path = format!("g/{i}.css");
        let owned: Vec<String> = chunk.iter().map(|s| (*s).to_owned()).collect();
        files.insert(path.clone(), stylesheet(&owned).into_bytes());
        let (mut exclude, mut globs) = (paused.to_vec(), Vec::new());
        for key in off.iter().chain(touching.iter()) {
            let (m, g) = key.excluded();
            exclude.extend(m);
            globs.extend(g);
        }
        let mut entry = json!({ "matches": ["<all_urls>"] });
        with(&mut entry, exclude, globs, &path);
        entries.push(entry);
        for key in &touching {
            let rest: Vec<String> = chunk
                .iter()
                .filter(|s| !excepted[key].contains(*s))
                .map(|s| (*s).to_owned())
                .collect();
            if rest.is_empty() {
                continue;
            }
            let css = stylesheet(&rest).into_bytes();
            let path = format!("g/{}.css", short_hash(&css));
            files.insert(path.clone(), css);
            // Narrower keys with their own copy, or no generic hiding, stay out of this one.
            let (mut exclude, mut globs) = (paused.to_vec(), Vec::new());
            for other in off.iter().chain(touching.iter()) {
                if other != key && key.covers(other) {
                    let (m, g) = other.excluded();
                    exclude.extend(m);
                    globs.extend(g);
                }
            }
            let mut entry = key.entry();
            with(&mut entry, exclude, globs, &path);
            entries.push(entry);
        }
    }
}

/// The newest generation folder under `adblock_dir`, if any.
pub fn current(adblock_dir: &Path) -> Option<(u32, PathBuf)> {
    std::fs::read_dir(adblock_dir)
        .ok()?
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            let n: u32 = name.strip_prefix("companion-")?.parse().ok()?;
            let path = e.path();
            path.join("manifest.json").exists().then_some((n, path))
        })
        .max_by_key(|(n, _)| *n)
}

/// Write a new generation: into a staging folder, renamed to `companion-<n>` once complete.
/// A failure removes the staging folder and changes nothing.
pub fn write(adblock_dir: &Path, input: &Input<'_>) -> Result<PathBuf, String> {
    let next = current(adblock_dir).map_or(1, |(n, _)| n + 1);
    let staging = adblock_dir.join("companion.staging");
    let _ = std::fs::remove_dir_all(&staging);
    let result = (|| {
        for (path, bytes) in files(input, next) {
            let file = staging.join(&path);
            if let Some(parent) = file.parent() {
                std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            std::fs::write(&file, bytes).map_err(|e| e.to_string())?;
        }
        let target = adblock_dir.join(format!("companion-{next}"));
        std::fs::rename(&staging, &target).map_err(|e| e.to_string())?;
        Ok(target)
    })();
    if result.is_err() {
        let _ = std::fs::remove_dir_all(&staging);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest(files: &BTreeMap<String, Vec<u8>>) -> serde_json::Value {
        serde_json::from_slice(&files["manifest.json"]).expect("manifest")
    }

    #[test]
    fn flt_21_the_id_comes_from_the_fixed_key() {
        let der = base64::engine::general_purpose::STANDARD
            .decode(PUBLIC_KEY)
            .expect("key");
        assert_eq!(id(), crx::ExtensionId::from_public_key(&der));
        assert_eq!(id().as_str().len(), 32);
    }

    #[test]
    fn flt_13_unsafe_selectors_never_reach_a_stylesheet() {
        for bad in [
            ".a{}",
            "}body{background:red",
            ".a;x",
            "@import",
            ".a[style*=\"x\"]",
            ".a[x='y']",
            "div:has(> a[href*=url(x)])",
            ".x { background: url(http://e.example) }",
            "a[x=image-set(1)]",
            "a\\62",
            "</style>",
            "",
            "  ",
        ] {
            assert!(!safe_selector(bad), "{bad:?}");
        }
        for good in [
            ".ad-banner",
            "#ad > div",
            "a[href^=ads]",
            "div[data-ad]:not(.x)",
        ] {
            assert!(safe_selector(good), "{good:?}");
        }
        let keys = BTreeSet::from([Key::Host("news.example".into())]);
        let code = |_: &str| HostCode {
            script: String::new(),
            selectors: vec![
                ".ad".into(),
                "}body{display:none".into(),
                ".x[a='1']".into(),
            ],
            ..HostCode::default()
        };
        let paused = BTreeSet::new();
        let files = files(
            &Input {
                keys: &keys,
                code: &code,
                paused: &paused,
                generic: &Default::default(),
            },
            1,
        );
        let css: Vec<&Vec<u8>> = files
            .iter()
            .filter(|(p, _)| p.ends_with(".css"))
            .map(|(_, b)| b)
            .collect();
        assert_eq!(css.len(), 1);
        assert_eq!(
            String::from_utf8_lossy(css[0]),
            ".ad { display: none !important; }\n"
        );
    }

    #[test]
    fn flt_17_keys_are_the_hosts_cosmetic_rules_name() {
        let text = "! comment\nnews.example,~sub.news.example##.ad\nwww.Shop.example#@#.x\ngoogle.*##+js(set, a, 1)\n##.generic\n/regex/##.x\nbad host##.y\nexample#?#div:has-text(x)\n[Adblock Plus]\n";
        let keys = keys([text]);
        assert_eq!(
            keys,
            BTreeSet::from([
                Key::Host("news.example".into()),
                Key::Host("sub.news.example".into()),
                Key::Host("www.shop.example".into()),
                Key::Entity("google".into()),
            ])
        );
    }

    #[test]
    fn flt_17_one_entry_runs_on_any_host_and_scriptlets_run_first_in_the_page_world() {
        let keys = BTreeSet::from([
            Key::Host("news.example".into()),
            Key::Host("sub.news.example".into()),
            Key::Host("quiet.news.example".into()),
            Key::Entity("tube".into()),
            Key::Host("www.tube.example".into()),
        ]);
        let code = |url: &str| match url {
            "https://news.example/" => HostCode {
                script: "parent();".into(),
                selectors: vec![".ad".into()],
                ..HostCode::default()
            },
            "https://sub.news.example/" => HostCode {
                script: "child();".into(),
                selectors: vec![],
                ..HostCode::default()
            },
            "https://tube.com/" => HostCode {
                script: "entity();".into(),
                selectors: vec![],
                ..HostCode::default()
            },
            "https://www.tube.example/" => HostCode {
                script: "entity();\nhost();".into(),
                selectors: vec![],
                ..HostCode::default()
            },
            _ => HostCode::default(),
        };
        let paused = BTreeSet::from(["paused.example".to_owned()]);
        let files = files(
            &Input {
                keys: &keys,
                code: &code,
                paused: &paused,
                generic: &Default::default(),
            },
            7,
        );
        let m = manifest(&files);
        assert_eq!(m["manifest_version"], 3);
        assert_eq!(m["name"], NAME);
        assert_eq!(m["key"], PUBLIC_KEY);
        assert_eq!(m["version"], "1.0.7");
        assert!(
            m.get("permissions").is_none()
                && m.get("background").is_none()
                && m.get("action").is_none()
        );
        let entries = m["content_scripts"].as_array().expect("entries");
        let find = |pattern: &str| {
            entries
                .iter()
                .find(|e| e["matches"][0] == pattern || e["include_globs"][0] == pattern)
                .unwrap_or_else(|| panic!("no entry for {pattern}: {entries:?}"))
        };
        let parent = find("*://*.news.example/*");
        let excluded: Vec<&str> = parent["exclude_matches"]
            .as_array()
            .expect("ex")
            .iter()
            .filter_map(|v| v.as_str())
            .collect();
        assert_eq!(
            excluded,
            vec![
                "*://*.quiet.news.example/*",
                "*://*.sub.news.example/*",
                "*://paused.example/*",
                "*://*.paused.example/*"
            ],
            "the narrower keys and paused hosts"
        );
        assert_eq!(parent["run_at"], "document_start");
        assert_eq!(parent["world"], "MAIN");
        assert_eq!(parent["all_frames"], true);
        assert_eq!(parent["match_origin_as_fallback"], true);
        let js = &files[parent["js"][0].as_str().expect("js")];
        assert_eq!(String::from_utf8_lossy(js), "(() => {\nparent();\n})();\n");
        assert!(parent["css"][0].as_str().expect("css").starts_with("h/"));
        let child = find("*://*.sub.news.example/*");
        assert!(
            child.get("css").is_none(),
            "the parent's selector is not repeated"
        );
        // A key with nothing to run has no entry; the parent still stays out of it.
        assert!(
            entries
                .iter()
                .all(|e| e["matches"][0] != "*://*.quiet.news.example/*")
        );
        let entity = find("*://tube.*/*");
        assert_eq!(entity["matches"][0], "<all_urls>");
        assert_eq!(entity["include_globs"][1], "*://*.tube.*/*");
        assert_eq!(entity["exclude_globs"][0], "*://www.tube.example/*");
        assert_eq!(entries.len(), 4);
    }

    #[test]
    fn flt_18_generic_selectors_are_the_hostless_plain_css_rules_minus_exceptions() {
        let text = "##.ad-slot\n##.kept\n#@#.kept\n###sponsor\n~quiet.example,~tube.*##.promo\n##.x:has-text(Ad)\n##+js(set, a, 1)\n##.styled:style(color: red)\nnews.example##.site-only\n##a[href*=\"url(\"]\n@@||nohide.example^$generichide\n@@||ghost.example^$ghide,domain=one.example|~two.example\n@@||path.example/x$generichide\n@@||other.example^$document\n";
        let g = generic([text]);
        assert_eq!(g.selectors, vec!["#sponsor", ".ad-slot", ".promo"]);
        assert_eq!(
            g.not_on,
            BTreeMap::from([
                (
                    Key::Host("quiet.example".into()),
                    BTreeSet::from([".promo".to_owned()])
                ),
                (
                    Key::Entity("tube".into()),
                    BTreeSet::from([".promo".to_owned()])
                ),
            ])
        );
        assert_eq!(
            g.generichide,
            BTreeSet::from([
                Key::Host("nohide.example".into()),
                Key::Host("ghost.example".into()),
                Key::Host("one.example".into()),
            ])
        );
    }

    #[test]
    fn flt_18_generic_hiding_covers_every_host_but_exceptions_and_paused_hosts() {
        let selectors: Vec<String> = (0..CHUNK + 2).map(|i| format!(".g{i:04}")).collect();
        let g = Generic {
            selectors: selectors.clone(),
            not_on: BTreeMap::from([(
                Key::Host("quiet.example".into()),
                BTreeSet::from([".g0000".to_owned()]),
            )]),
            generichide: BTreeSet::from([Key::Host("nohide.example".into())]),
        };
        let keys = BTreeSet::from([Key::Host("site.example".into())]);
        let code = |url: &str| match url {
            // A site rule and a generic one; the generic one is not repeated per site.
            "https://site.example/" => HostCode {
                selectors: vec![".only-here".into(), ".g0001".into()],
                exceptions: vec![format!(".g{:04}", CHUNK + 1)],
                ..HostCode::default()
            },
            "https://nohide.example/" => HostCode {
                generichide: true,
                ..HostCode::default()
            },
            _ => HostCode::default(),
        };
        let paused = BTreeSet::from(["paused.example".to_owned()]);
        let files = files(
            &Input {
                keys: &keys,
                code: &code,
                paused: &paused,
                generic: &g,
            },
            1,
        );
        let m = manifest(&files);
        let entries = m["content_scripts"].as_array().expect("entries");
        let css_of = |e: &serde_json::Value| {
            String::from_utf8_lossy(&files[e["css"][0].as_str().expect("css")]).into_owned()
        };
        let site = entries
            .iter()
            .find(|e| {
                e["matches"][0] == "*://*.site.example/*"
                    && e.get("js").is_none()
                    && !css_of(e).contains(".g0")
            })
            .expect("site entry");
        assert_eq!(css_of(site), ".only-here { display: none !important; }\n");
        // Two chunks for every page; CSS also hides elements added later, so no script runs.
        let chunks: Vec<&serde_json::Value> = entries
            .iter()
            .filter(|e| e["matches"][0] == "<all_urls>")
            .collect();
        assert_eq!(chunks.len(), 2);
        assert_eq!(chunks[0]["css"][0], "g/0.css");
        assert_eq!(css_of(chunks[0]).lines().count(), CHUNK);
        assert!(
            chunks
                .iter()
                .all(|c| c.get("js").is_none() && c["all_frames"] == true)
        );
        let excluded = |c: &serde_json::Value| -> Vec<String> {
            c["exclude_matches"]
                .as_array()
                .expect("excludes")
                .iter()
                .map(|v| v.as_str().unwrap_or_default().to_owned())
                .collect()
        };
        // Chunk 0 holds .g0000 (excepted on quiet.example); chunk 1 holds the selector
        // site.example excepts. Paused and generichide hosts are out of both.
        for (chunk, host) in [(chunks[0], "quiet.example"), (chunks[1], "site.example")] {
            let ex = excluded(chunk);
            for want in [
                "*://paused.example/*",
                "*://*.paused.example/*",
                "*://*.nohide.example/*",
                &format!("*://*.{host}/*"),
            ] {
                assert!(ex.iter().any(|e| e == want), "{want} not in {ex:?}");
            }
        }
        assert!(!excluded(chunks[0]).contains(&"*://*.site.example/*".to_owned()));
        // Each excepting host gets its chunk back without the excepted selector.
        let copy = |host: &str| {
            entries
                .iter()
                .find(|e| e["matches"][0] == format!("*://*.{host}/*") && css_of(e).contains(".g0"))
                .unwrap_or_else(|| panic!("no copy for {host}"))
        };
        let quiet = css_of(copy("quiet.example"));
        assert_eq!(quiet.lines().count(), CHUNK - 1);
        assert!(!quiet.contains(".g0000 "));
        let site_copy = css_of(copy("site.example"));
        assert_eq!(
            site_copy,
            format!(".g{:04} {{ display: none !important; }}\n", CHUNK)
        );
        assert!(
            entries
                .iter()
                .all(|e| e["matches"][0] != "*://*.nohide.example/*"),
            "nothing generic on a generichide host"
        );
    }

    #[test]
    fn flt_17_a_generation_is_staged_then_numbered() {
        let dir = tempfile::tempdir().expect("tempdir");
        let keys = BTreeSet::from([Key::Host("news.example".into())]);
        let code = |_: &str| HostCode {
            script: "x();".into(),
            selectors: vec![],
            ..HostCode::default()
        };
        let paused = BTreeSet::new();
        let input = Input {
            keys: &keys,
            code: &code,
            paused: &paused,
            generic: &Default::default(),
        };
        let first = write(dir.path(), &input).expect("first");
        assert_eq!(first, dir.path().join("companion-1"));
        let second = write(dir.path(), &input).expect("second");
        assert_eq!(second, dir.path().join("companion-2"));
        assert_eq!(current(dir.path()), Some((2, second.clone())));
        assert!(!dir.path().join("companion.staging").exists());
        assert!(second.join("manifest.json").exists());
        std::fs::create_dir_all(dir.path().join("companion-9")).expect("dir");
        assert_eq!(
            current(dir.path()).map(|(n, _)| n),
            Some(2),
            "a folder without a manifest is not one"
        );
    }
}
