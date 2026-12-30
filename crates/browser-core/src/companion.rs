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
            // A reserved TLD no list names (RFC 2606), so the answer holds only the `name.*`
            // rules, never a real `name.com`'s own host rules (FLT-17).
            Key::Entity(n) => format!("https://{n}.invalid/"),
        }
    }

    /// Whether this key covers `other`: the same key, or a host under it.
    fn covers(&self, other: &Key) -> bool {
        match other {
            Key::Host(h) => self.covers_host(h),
            Key::Entity(_) => self == other,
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

/// The worker that inserts hiding rules, and the page script that reports class and id names.
const WORKER: &str = include_str!("companion/sw.js");
const PAGE_SCRIPT: &str = include_str!("companion/cs.js");

/// What a generation needs.
pub struct Input<'a> {
    pub keys: &'a BTreeSet<Key>,
    /// A key's code, from the engine's answer for its URL.
    pub code: &'a dyn Fn(&str) -> HostCode,
    /// Hosts where the user paused the ad blocker (FLT-20).
    pub paused: &'a BTreeSet<String>,
    /// Generic hiding (FLT-18).
    pub generic: &'a Generic,
    /// A scriptlet function's definition with its dependencies, by function name.
    pub library: &'a dyn Fn(&str) -> Option<String>,
}

impl std::fmt::Debug for Input<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Input")
            .field("keys", &self.keys.len())
            .field("paused", self.paused)
            .finish_non_exhaustive()
    }
}

/// The scriptlet calls in an engine-assembled script: `(function, arguments)`, in order.
/// adblock-rust appends each call as `try {\n<fn>(<args>)\n} catch ( e ) { }\n` after the
/// definitions.
pub fn calls(script: &str) -> Vec<(String, String)> {
    const END: &str = "\n} catch ( e ) { }\n";
    const START: &str = "try {\n";
    let mut rest = script;
    let mut out = Vec::new();
    while let Some(body) = rest.strip_suffix(END) {
        let Some(at) = body.rfind(START) else { break };
        let call = &body[at + START.len()..];
        rest = &body[..at];
        let Some(open) = call.find('(') else { continue };
        let name = &call[..open];
        let valid = !name.is_empty()
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'$');
        if valid && call.ends_with(')') {
            out.push((name.to_owned(), call[open + 1..call.len() - 1].to_owned()));
        }
    }
    out.reverse();
    out
}

/// The key a pattern names in the page-side tables: the host, or `name.*`.
fn table_key(key: &Key) -> String {
    match key {
        Key::Host(h) => h.clone(),
        Key::Entity(n) => format!("{n}.*"),
    }
}

/// Whether a key in `marked` covers `key` from above (not `key` itself).
fn under(key: &Key, hosts: &BTreeSet<&str>, entities: &BTreeSet<&str>) -> bool {
    match key {
        Key::Host(h) => {
            let mut rest = h.as_str();
            while let Some((_, parent)) = rest.split_once('.') {
                if hosts.contains(parent) {
                    return true;
                }
                rest = parent;
            }
            let labels: Vec<&str> = h.split('.').collect();
            (0..labels.len()).any(|i| {
                (i + 1..labels.len()).any(|j| entities.contains(labels[i..j].join(".").as_str()))
            })
        }
        Key::Entity(_) => false,
    }
}

fn excludes(paused: &BTreeSet<String>) -> Vec<String> {
    paused
        .iter()
        .flat_map(|h| [format!("*://{h}/*"), format!("*://*.{h}/*")])
        .collect()
}

/// Finds the most specific key of the page's host in the table `T`, as the worker does.
const LOOKUP: &str = "const own = (o, k) => Object.prototype.hasOwnProperty.call(o, k);
const host = (() => { try { return new URL(self.origin).hostname; } catch (e) { return ''; } })();
const labels = host.split('.');
let calls;
for (let i = 0; i < labels.length && calls === undefined; i++) {
  const k = labels.slice(i).join('.');
  if (own(T, k)) calls = T[k];
}
for (let i = 0; i < labels.length && calls === undefined; i++) {
  for (let j = labels.length - 1; j > i && calls === undefined; j--) {
    const k = labels.slice(i, j).join('.') + '.*';
    if (own(T, k)) calls = T[k];
  }
}
if (!calls || !calls.length) return;
";

/// The manifest and files of one generation, by path.
pub fn files(input: &Input<'_>, generation: u32) -> BTreeMap<String, Vec<u8>> {
    let mut files = BTreeMap::new();
    let generic: BTreeSet<&str> = input.generic.selectors.iter().map(String::as_str).collect();
    // Every key that may change what a host gets, with the engine's complete answer for it.
    let candidates: BTreeSet<&Key> = input
        .keys
        .iter()
        .chain(input.generic.not_on.keys())
        .chain(input.generic.generichide.iter())
        .collect();
    let mut code: BTreeMap<&Key, HostCode> = BTreeMap::new();
    for key in &candidates {
        code.insert(key, (input.code)(&key.url()));
    }
    let paused = excludes(input.paused);
    let mut entries = Vec::new();

    // Hiding: the worker's tables (FLT-18, ADB-02).
    let mut records = serde_json::Map::new();
    for (key, c) in &code {
        let site: Vec<&String> = c
            .selectors
            .iter()
            .filter(|s| plain(s) && !generic.contains(s.as_str()))
            .collect();
        let mut except: BTreeSet<&str> = c
            .exceptions
            .iter()
            .filter_map(|s| generic.get(s.as_str()).copied())
            .collect();
        for (negated, sels) in &input.generic.not_on {
            if negated.covers(key) {
                except.extend(sels.iter().filter_map(|s| generic.get(s.as_str()).copied()));
            }
        }
        let mut record = serde_json::Map::new();
        if !site.is_empty() {
            record.insert("s".into(), json!(site));
        }
        if !except.is_empty() {
            record.insert("x".into(), json!(except));
        }
        if c.generichide {
            record.insert("g".into(), json!(1));
        }
        if !record.is_empty() {
            records.insert(table_key(key), serde_json::Value::Object(record));
        }
    }
    // A key under one with a record keeps its own (empty) answer: the engine folded the
    // parent's rules into it, minus what it excepts.
    {
        let (hosts, entities): (BTreeSet<&str>, BTreeSet<&str>) = {
            let mut h = BTreeSet::new();
            let mut e = BTreeSet::new();
            for k in records.keys() {
                match k.strip_suffix(".*") {
                    Some(n) => e.insert(n),
                    None => h.insert(k.as_str()),
                };
            }
            (h, e)
        };
        let empty: Vec<String> = candidates
            .iter()
            .filter(|k| !records.contains_key(&table_key(k)) && under(k, &hosts, &entities))
            .map(|k| table_key(k))
            .collect();
        for k in empty {
            records.insert(k, json!({}));
        }
    }
    let mut cls: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    let mut ids: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    let mut misc: Vec<&str> = Vec::new();
    for s in &generic {
        let token = |rest: &'_ str| -> String {
            rest.chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
                .collect()
        };
        match (s.strip_prefix('.'), s.strip_prefix('#')) {
            (Some(rest), _) if !token(rest).is_empty() => {
                let t = token(rest);
                cls.entry(&s[1..1 + t.len()]).or_default().push(s)
            }
            (_, Some(rest)) if !token(rest).is_empty() => {
                let t = token(rest);
                ids.entry(&s[1..1 + t.len()]).or_default().push(s)
            }
            _ => misc.push(s),
        }
    }
    let data = json!({ "keys": records, "cls": cls, "ids": ids, "misc": misc });
    files.insert(
        "data.json".into(),
        serde_json::to_vec(&data).unwrap_or_default(),
    );
    files.insert("sw.js".into(), WORKER.as_bytes().to_vec());
    files.insert("cs.js".into(), PAGE_SCRIPT.as_bytes().to_vec());
    let mut page = json!({
        "matches": ["<all_urls>"],
        "js": ["cs.js"],
        "run_at": "document_start",
        "all_frames": true,
        "match_origin_as_fallback": true,
    });
    if !paused.is_empty() {
        page["exclude_matches"] = json!(paused);
    }
    entries.push(page);

    // Scriptlets: one file per function, with each host's calls (FLT-17).
    let mut groups: BTreeMap<String, BTreeMap<&Key, Vec<String>>> = BTreeMap::new();
    for key in input.keys {
        for (name, args) in calls(&code[key].script) {
            groups
                .entry(name)
                .or_default()
                .entry(key)
                .or_default()
                .push(args);
        }
    }
    for (name, using) in &groups {
        let Some(library) = (input.library)(name) else {
            tracing::warn!("scriptlet {name} has no definition; skipped");
            continue;
        };
        let hosts: BTreeSet<&str> = using
            .keys()
            .filter_map(|k| match k {
                Key::Host(h) => Some(h.as_str()),
                Key::Entity(_) => None,
            })
            .collect();
        let entities: BTreeSet<&str> = using
            .keys()
            .filter_map(|k| match k {
                Key::Entity(n) => Some(n.as_str()),
                Key::Host(_) => None,
            })
            .collect();
        let mut table = String::from("{");
        let mut push = |key: &Key, list: &[String]| {
            if table.len() > 1 {
                table.push(',');
            }
            table.push_str(&serde_json::to_string(&table_key(key)).unwrap_or_default());
            table.push_str(":[");
            let calls: Vec<String> = list.iter().map(|a| format!("[{a}]")).collect();
            table.push_str(&calls.join(","));
            table.push(']');
        };
        for (key, list) in using {
            push(key, list);
        }
        // A key below a user of this function that does not call it stops the lookup there.
        for key in input.keys {
            if !using.contains_key(key) && under(key, &hosts, &entities) {
                push(key, &[]);
            }
        }
        table.push('}');
        let js = format!(
            "(() => {{\nconst T = {table};\n{LOOKUP}{library}\nfor (const a of calls) {{ try {{ {name}(...a); }} catch (e) {{ }} }}\n}})();\n"
        );
        let path = format!("s/{name}.js");
        files.insert(path.clone(), js.into_bytes());
        let common = |entry: &mut serde_json::Value, exclude: Vec<String>| {
            if !exclude.is_empty() {
                entry["exclude_matches"] = json!(exclude);
            }
            entry["js"] = json!([path]);
            entry["world"] = json!("MAIN");
            entry["run_at"] = json!("document_start");
            entry["all_frames"] = json!(true);
            entry["match_origin_as_fallback"] = json!(true);
        };
        // Globs, not match patterns: a match pattern is also a host permission, which Chromium
        // copies into every renderer; with thousands of hosts that cost seconds and megabytes.
        // Unlike a match pattern, a glob sees the port, hence the `:*` form. A glob also matches
        // look-alike hosts and URLs that only name the host in their path; the file's own lookup
        // of the page's host then finds nothing to run.
        if !hosts.is_empty() {
            let globs: Vec<String> = hosts
                .iter()
                .flat_map(|h| [format!("*://*{h}/*"), format!("*://*{h}:*")])
                .collect();
            let mut entry = json!({ "matches": ["<all_urls>"], "include_globs": globs });
            common(&mut entry, paused.clone());
            entries.push(entry);
        }
        if !entities.is_empty() {
            let globs: Vec<String> = entities
                .iter()
                .flat_map(|n| [format!("*://{n}.*/*"), format!("*://*.{n}.*/*")])
                .collect();
            // Hosts the host entry covers stay out, so the file runs once.
            let mut exclude = paused.clone();
            for h in &hosts {
                if entities
                    .iter()
                    .any(|n| Key::Entity((*n).to_owned()).covers_host(h))
                {
                    exclude.push(format!("*://*.{h}/*"));
                }
            }
            let mut entry = json!({ "matches": ["<all_urls>"], "include_globs": globs });
            common(&mut entry, exclude);
            entries.push(entry);
        }
    }
    let manifest = json!({
        "manifest_version": 3,
        "name": NAME,
        "version": format!("1.{}.{}", generation / 65_536, generation % 65_536),
        "key": PUBLIC_KEY,
        "permissions": ["scripting"],
        "host_permissions": ["<all_urls>"],
        "background": { "service_worker": "sw.js" },
        "content_scripts": entries,
    });
    files.insert(
        "manifest.json".into(),
        serde_json::to_vec_pretty(&manifest).unwrap_or_default(),
    );
    files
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

/// Whether `generation` runs this build's scripts. One written by an earlier build is
/// regenerated at start-up, so an update of the browser reaches the page code (FLT-17).
pub fn is_current_code(generation: &Path) -> bool {
    let same = |name: &str, code: &str| {
        std::fs::read(generation.join(name)).is_ok_and(|b| b == code.as_bytes())
    };
    same("sw.js", WORKER) && same("cs.js", PAGE_SCRIPT)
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
        // Only safe selectors reach the worker's tables, which become a stylesheet.
        let keys = BTreeSet::from([Key::Host("news.example".into())]);
        let code = |_: &str| HostCode {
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
                library: &|_: &str| None,
            },
            1,
        );
        let data: serde_json::Value = serde_json::from_slice(&files["data.json"]).expect("data");
        assert_eq!(
            data["keys"]["news.example"]["s"],
            serde_json::json!([".ad"])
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
        let call =
            |name: &str, args: &str| format!("try {{\n{name}({args})\n}} catch ( e ) {{ }}\n");
        let code = |url: &str| {
            let script = match url {
                "https://news.example/" => call("setFlag", "'a', '1'"),
                "https://sub.news.example/" => call("setFlag", "'a', '2'") + &call("other", "'x'"),
                "https://tube.invalid/" => call("setFlag", "'t', '1'"),
                "https://www.tube.example/" => call("setFlag", "'w', '1'"),
                _ => String::new(),
            };
            HostCode {
                script: format!("function setFlag(n, v) {{ window[n] = v; }}\n{script}"),
                ..HostCode::default()
            }
        };
        let library = |name: &str| match name {
            "setFlag" => Some("function setFlag(n, v) { window[n] = v; }".to_owned()),
            _ => None,
        };
        let paused = BTreeSet::from(["paused.example".to_owned()]);
        let files = files(
            &Input {
                keys: &keys,
                code: &code,
                paused: &paused,
                generic: &Default::default(),
                library: &library,
            },
            7,
        );
        let m = manifest(&files);
        assert_eq!(m["manifest_version"], 3);
        assert_eq!(m["name"], NAME);
        assert_eq!(m["key"], PUBLIC_KEY);
        assert_eq!(m["version"], "1.0.7");
        assert_eq!(m["permissions"], serde_json::json!(["scripting"]));
        assert!(m.get("action").is_none(), "no toolbar UI");
        let entries = m["content_scripts"].as_array().expect("entries");
        // One file per scriptlet function; `other` has no definition and is skipped.
        assert!(files.contains_key("s/setFlag.js") && !files.contains_key("s/other.js"));
        let js = String::from_utf8_lossy(&files["s/setFlag.js"]).into_owned();
        // Each host's own calls; a key below a caller that does not call it stops the lookup.
        assert!(js.starts_with("(() => {\nconst T = {"), "{js}");
        for row in [
            "\"news.example\":[['a', '1']]",
            "\"sub.news.example\":[['a', '2']]",
            "\"quiet.news.example\":[]",
            "\"tube.*\":[['t', '1']]",
            "\"www.tube.example\":[['w', '1']]",
        ] {
            assert!(js.contains(row), "{row} in {js}");
        }
        assert!(js.contains("function setFlag(n, v)") && js.ends_with("})();\n"));
        let of_file: Vec<&serde_json::Value> = entries
            .iter()
            .filter(|e| e["js"][0] == "s/setFlag.js")
            .collect();
        assert_eq!(of_file.len(), 2, "a host entry and an entity entry");
        for e in &of_file {
            assert_eq!(e["world"], "MAIN");
            assert_eq!(e["run_at"], "document_start");
            assert_eq!(e["all_frames"], true);
            assert_eq!(e["match_origin_as_fallback"], true);
            assert_eq!(e["matches"], serde_json::json!(["<all_urls>"]));
        }
        let globs = of_file[0]["include_globs"].as_array().expect("globs");
        assert!(globs.contains(&serde_json::json!("*://*news.example/*")));
        assert!(globs.contains(&serde_json::json!("*://*news.example:*")));
        assert_eq!(
            of_file[0]["exclude_matches"],
            serde_json::json!(["*://paused.example/*", "*://*.paused.example/*"])
        );
        assert_eq!(
            of_file[1]["include_globs"],
            serde_json::json!(["*://tube.*/*", "*://*.tube.*/*"])
        );
        // The entity entry leaves out the host the host entry already covers: it runs once.
        assert!(
            of_file[1]["exclude_matches"]
                .as_array()
                .expect("ex")
                .contains(&serde_json::json!("*://*.www.tube.example/*"))
        );
    }

    #[test]
    fn flt_17_calls_are_read_from_the_engines_script() {
        let script = "function a(x) {\n  try {\n} catch ( e ) { }\n}\ntry {\nsetFlag('a', '1')\n} catch ( e ) { }\ntry {\nabort$On('x, y', \"z\")\n} catch ( e ) { }\n";
        assert_eq!(
            calls(script),
            vec![
                ("setFlag".to_owned(), "'a', '1'".to_owned()),
                ("abort$On".to_owned(), "'x, y', \"z\"".to_owned()),
            ]
        );
        assert!(calls("function a() {}\n").is_empty());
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
        let g = Generic {
            selectors: vec![
                "#sponsor".into(),
                "#sponsor > div".into(),
                ".ad-slot".into(),
                ".ad-slot.big".into(),
                "AMP-AD".into(),
                "[data-ad]".into(),
            ],
            not_on: BTreeMap::from([(
                Key::Host("quiet.example".into()),
                BTreeSet::from([".ad-slot".to_owned()]),
            )]),
            generichide: BTreeSet::from([Key::Host("nohide.example".into())]),
        };
        let keys = BTreeSet::from([
            Key::Host("site.example".into()),
            Key::Host("www.site.example".into()),
        ]);
        let code = |url: &str| match url {
            // A site rule and a generic one: the generic one is not repeated per site.
            "https://site.example/" => HostCode {
                selectors: vec![".only-here".into(), ".ad-slot".into()],
                exceptions: vec!["[data-ad]".into()],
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
                library: &|_: &str| None,
            },
            1,
        );
        let data: serde_json::Value = serde_json::from_slice(&files["data.json"]).expect("data");
        // Generic selectors by the class or id they start with, the rest for every page.
        assert_eq!(
            data["cls"],
            serde_json::json!({ "ad-slot": [".ad-slot", ".ad-slot.big"] })
        );
        assert_eq!(
            data["ids"],
            serde_json::json!({ "sponsor": ["#sponsor", "#sponsor > div"] })
        );
        assert_eq!(data["misc"], serde_json::json!(["AMP-AD", "[data-ad]"]));
        // Per host: its own selectors, the generic ones it excepts, and generichide.
        assert_eq!(
            data["keys"]["site.example"],
            serde_json::json!({ "s": [".only-here"], "x": ["[data-ad]"] })
        );
        assert_eq!(
            data["keys"]["quiet.example"],
            serde_json::json!({ "x": [".ad-slot"] })
        );
        assert_eq!(
            data["keys"]["nohide.example"],
            serde_json::json!({ "g": 1 })
        );
        // A host below one with a record keeps its own complete (here empty) answer.
        assert_eq!(data["keys"]["www.site.example"], serde_json::json!({}));
        // The page script runs everywhere but paused hosts, in the extension's own world.
        let m = manifest(&files);
        let page = &m["content_scripts"][0];
        assert_eq!(page["js"], serde_json::json!(["cs.js"]));
        assert!(
            page.get("world").is_none(),
            "isolated, not the page's world"
        );
        assert_eq!(page["matches"], serde_json::json!(["<all_urls>"]));
        assert_eq!(page["all_frames"], true);
        assert_eq!(
            page["exclude_matches"],
            serde_json::json!(["*://paused.example/*", "*://*.paused.example/*"])
        );
        assert_eq!(m["background"]["service_worker"], "sw.js");
        assert!(files.contains_key("sw.js") && files.contains_key("cs.js"));
        // Rules go in as a user stylesheet, which a page cannot read (FLT-19).
        let sw = String::from_utf8_lossy(&files["sw.js"]).into_owned();
        assert!(sw.contains("origin: 'USER'") && sw.contains("insertCSS"));
        // The page script reports names and adds nothing to the page.
        let cs = String::from_utf8_lossy(&files["cs.js"]).into_owned();
        assert!(cs.contains("MutationObserver") && !cs.contains("createElement"));
    }

    #[test]
    fn flt_17_a_generation_from_an_earlier_build_is_not_current() {
        let dir = tempfile::tempdir().expect("tempdir");
        let keys = BTreeSet::new();
        let paused = BTreeSet::new();
        let input = Input {
            keys: &keys,
            code: &|_: &str| HostCode::default(),
            paused: &paused,
            generic: &Default::default(),
            library: &|_: &str| None,
        };
        let generation = write(dir.path(), &input).expect("written");
        assert!(is_current_code(&generation));
        std::fs::write(generation.join("sw.js"), "// an older worker").expect("write");
        assert!(!is_current_code(&generation), "an older worker");
        let generation = write(dir.path(), &input).expect("written");
        std::fs::write(generation.join("cs.js"), "// an older page script").expect("write");
        assert!(!is_current_code(&generation), "an older page script");
        assert!(
            !is_current_code(&dir.path().join("companion-99")),
            "none at all"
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
            library: &|_: &str| None,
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
