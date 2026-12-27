//! uBlock Origin's scriptlets and stand-ins, downloaded at a release tag and converted for
//! adblock-rust (FLT-15, FLT-16, N6).
//!
//! Nothing from uBlock Origin ships in the browser: a copy is fetched from jsDelivr at the
//! newest release tag into `adblock/ubo/<tag>`, and only code from a complete copy is ever run.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};

use ::adblock::resources::{MimeType, PermissionMask, Resource, ResourceType};
use base64::Engine as _;

use crate::install::{Downloader, Fetched, NetError};
use crate::store;

/// The releases jsDelivr lists for uBlock Origin.
pub const VERSIONS_URL: &str = "https://data.jsdelivr.com/v1/packages/gh/gorhill/uBlock";
/// Where a tag's files are served; the tag and a path under `src/` follow.
pub const CDN: &str = "https://cdn.jsdelivr.net/gh/gorhill/uBlock@";

/// The module every scriptlet is reached from.
const ENTRY: &str = "js/resources/scriptlets.js";
/// The index of stand-ins, and their folder.
const STAND_IN_INDEX: &str = "js/redirect-resources.js";
const STAND_IN_DIR: &str = "web_accessible_resources";

const MAX_FILE: u64 = 4 * 1024 * 1024;
const MAX_TOTAL: u64 = 16 * 1024 * 1024;
/// A complete copy holds this file; a folder without it is never used.
const COMPLETE: &str = ".complete";

/// The permission bit every uBlock Origin scriptlet and stand-in needs; only the default lists
/// carry it, so a list the user added runs none (FLT-13).
const SCRIPTLETS: PermissionMask = PermissionMask::from_bits(0b01);
/// The bit uBlock Origin's trusted-only scriptlets (`requiresTrust`) also need.
const TRUSTED: PermissionMask = PermissionMask::from_bits(0b10);
/// What a default list's rules may run: every scriptlet, trusted ones included, since FLT-17
/// runs a default list's scriptlet rules and uBlock Origin's own YouTube fixes are trusted-only.
pub const DEFAULT_LISTS: PermissionMask = PermissionMask::from_bits(0b11);

/// The newest release tag: the first listed version made of digits and dots only (FLT-15).
pub fn newest_release(versions_json: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(versions_json).ok()?;
    value["versions"]
        .as_array()?
        .iter()
        .filter_map(|v| v["version"].as_str())
        .find(|v| {
            !v.is_empty()
                && v.bytes().all(|b| b.is_ascii_digit() || b == b'.')
                && !v.starts_with('.')
                && !v.ends_with('.')
                && !v.contains("..")
        })
        .map(str::to_owned)
}

/// The folder of the newest complete copy under `adblock_dir`, if any.
pub fn current_copy(adblock_dir: &Path) -> Option<(String, PathBuf)> {
    let root = adblock_dir.join("ubo");
    let mut copies: Vec<(Vec<u32>, String, PathBuf)> = std::fs::read_dir(&root)
        .ok()?
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            let parts: Option<Vec<u32>> = name.split('.').map(|p| p.parse().ok()).collect();
            let path = e.path();
            path.join(COMPLETE).exists().then_some((parts?, name, path))
        })
        .collect();
    copies.sort();
    copies.pop().map(|(_, name, path)| (name, path))
}

/// A path under `src/` that an import names, resolved against the importing file and kept
/// inside `js/`; `None` for anything else.
fn resolve(from: &str, import: &str) -> Option<String> {
    if !import.ends_with(".js") || !(import.starts_with("./") || import.starts_with("../")) {
        return None;
    }
    let mut parts: Vec<&str> = from.split('/').collect();
    parts.pop();
    for component in Path::new(import).components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                parts.pop()?;
            }
            Component::Normal(p) => parts.push(p.to_str()?),
            _ => return None,
        }
    }
    let path = parts.join("/");
    (path.starts_with("js/") && path.split('/').all(is_plain_name)).then_some(path)
}

fn is_plain_name(part: &str) -> bool {
    !part.is_empty()
        && part != "."
        && part != ".."
        && part
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
}

/// The modules a module imports: `import './x.js'` and `... from './x.js'`.
fn imports(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        let spec = if let Some(rest) = line.strip_prefix("import ") {
            match rest.rfind(" from ") {
                Some(i) => &rest[i + " from ".len()..],
                None => rest,
            }
        } else if let Some(i) = line.find("} from ") {
            &line[i + "} from ".len()..]
        } else {
            continue;
        };
        if let Some(q) = quoted(spec).into_iter().next() {
            out.push(q);
        }
    }
    out
}

/// The quoted strings in `text`, in order.
fn quoted(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(i) = rest.find(['\'', '"', '`']) {
        let q = rest.as_bytes()[i] as char;
        let after = &rest[i + 1..];
        let Some(j) = after.find(q) else { break };
        out.push(after[..j].to_owned());
        rest = &after[j + 1..];
    }
    out
}

/// The stand-in names the index's `Map` lists, in order.
fn stand_in_names(index: &str) -> Vec<String> {
    index
        .lines()
        .filter_map(|l| l.trim().strip_prefix("[ "))
        .filter_map(|rest| quoted(rest).into_iter().next())
        .filter(|n| is_plain_name(n))
        .collect()
}

/// The aliases of each stand-in in the index.
fn stand_in_aliases(index: &str) -> BTreeMap<String, Vec<String>> {
    let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut current: Option<String> = None;
    for line in index.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("[ ") {
            current = quoted(rest).into_iter().next();
            if let Some(name) = &current {
                out.entry(name.clone()).or_default();
            }
        } else if let (Some(name), Some(rest)) = (&current, line.strip_prefix("alias:")) {
            out.entry(name.clone()).or_default().extend(quoted(rest));
        } else if line.starts_with("} ]") {
            current = None;
        }
    }
    out
}

/// Download the copy of `tag` into `adblock/ubo/<tag>`: the scriptlet modules reached from
/// `scriptlets.js`, the stand-in index and every stand-in it names (FLT-15). Files go to a
/// staging folder that becomes the copy only when every one arrived; on any failure the
/// staging folder is removed and the previous copy stays. Older copies are deleted after.
pub fn fetch_copy(
    adblock_dir: &Path,
    downloader: &dyn Downloader,
    tag: &str,
) -> Result<PathBuf, String> {
    if newest_release(&format!(r#"{{"versions":[{{"version":"{tag}"}}]}}"#)).as_deref() != Some(tag)
    {
        return Err(format!("not a release tag: {tag}"));
    }
    let root = adblock_dir.join("ubo");
    let target = root.join(tag);
    if target.join(COMPLETE).exists() {
        return Ok(target);
    }
    let staging = root.join(format!(".staging-{tag}"));
    let _ = std::fs::remove_dir_all(&staging);
    std::fs::create_dir_all(&staging).map_err(|e| e.to_string())?;
    let result = download_into(&staging, downloader, tag).and_then(|()| {
        store::atomic_write(&staging.join(COMPLETE), tag.as_bytes()).map_err(|e| e.to_string())?;
        let _ = std::fs::remove_dir_all(&target);
        std::fs::rename(&staging, &target).map_err(|e| e.to_string())
    });
    if let Err(e) = result {
        let _ = std::fs::remove_dir_all(&staging);
        return Err(e);
    }
    if let Ok(entries) = std::fs::read_dir(&root) {
        for entry in entries.flatten() {
            if entry.file_name() != std::ffi::OsStr::new(tag) {
                let _ = std::fs::remove_dir_all(entry.path());
            }
        }
    }
    Ok(target)
}

fn download_into(staging: &Path, downloader: &dyn Downloader, tag: &str) -> Result<(), String> {
    let mut total = 0u64;
    let mut get = |path: &str| -> Result<Vec<u8>, String> {
        let url = format!("{CDN}{tag}/src/{path}");
        let bytes = match downloader.fetch(&url, None, MAX_FILE) {
            Ok(Fetched::Body { bytes, .. }) => bytes,
            Ok(Fetched::NotModified) => return Err(format!("{url}: unexpected 304")),
            Err(NetError::TooLarge { .. }) => return Err(format!("{url}: file larger than 4 MiB")),
            Err(e) => return Err(format!("{url}: {e}")),
        };
        total += bytes.len() as u64;
        if total > MAX_TOTAL {
            return Err("uBlock Origin copy larger than 16 MiB".into());
        }
        let file = staging.join(path);
        if let Some(parent) = file.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        std::fs::write(&file, &bytes).map_err(|e| e.to_string())?;
        Ok(bytes)
    };
    let mut seen = BTreeSet::new();
    let mut queue = vec![ENTRY.to_owned()];
    while let Some(path) = queue.pop() {
        if !seen.insert(path.clone()) {
            continue;
        }
        let bytes = get(&path)?;
        let text = String::from_utf8_lossy(&bytes);
        for import in imports(&text) {
            if let Some(next) = resolve(&path, &import) {
                if !seen.contains(&next) {
                    queue.push(next);
                }
            }
        }
    }
    let index = get(STAND_IN_INDEX)?;
    let names = stand_in_names(&String::from_utf8_lossy(&index));
    if names.is_empty() {
        return Err("the stand-in index names no stand-in".into());
    }
    for name in names {
        get(&format!("{STAND_IN_DIR}/{name}"))?;
    }
    Ok(())
}

/// A top-level `function` or `class` block of a module, by identifier.
fn blocks(text: &str) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let lines: Vec<&str> = text.lines().collect();
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        let plain = line.strip_prefix("export ").unwrap_or(line);
        let ident = ["async function ", "function ", "class "]
            .iter()
            .find_map(|k| plain.strip_prefix(k))
            .map(|rest| {
                rest.split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$'))
                    .next()
                    .unwrap_or("")
                    .to_owned()
            })
            .filter(|n| !n.is_empty());
        if let Some(ident) = ident {
            let mut body = vec![plain];
            i += 1;
            while i < lines.len() && lines[i] != "}" {
                body.push(lines[i]);
                i += 1;
            }
            body.push("}");
            out.insert(ident, body.join("\n"));
        }
        i += 1;
    }
    out
}

/// `import { A as B }` and `export const X = B;` aliases of a module, as alias -> name.
fn aliases(text: &str) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for line in text.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("import {") {
            let names = rest.split('}').next().unwrap_or("");
            for item in names.split(',') {
                let mut words = item.split_whitespace();
                if let (Some(a), Some("as"), Some(b)) = (words.next(), words.next(), words.next()) {
                    out.insert(b.to_owned(), a.to_owned());
                }
            }
        } else if let Some(rest) = line.strip_prefix("export const ") {
            if let Some((name, value)) = rest.trim_end_matches(';').split_once('=') {
                let (name, value) = (name.trim(), value.trim());
                if value
                    .chars()
                    .all(|c| c.is_alphanumeric() || c == '_' || c == '$')
                {
                    out.insert(name.to_owned(), value.to_owned());
                }
            }
        }
    }
    out
}

/// One scriptlet declaration: the identifier of its function and its object text.
fn declarations(text: &str) -> Vec<(String, String)> {
    let lines: Vec<&str> = text.lines().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        let start = if let Some(rest) = line.strip_prefix("registerScriptlet(") {
            Some(rest.split(',').next().unwrap_or("").trim().to_owned())
        } else if line.starts_with("builtinScriptlets.push({") {
            Some(String::new())
        } else {
            None
        };
        if let Some(mut ident) = start {
            let mut object = String::new();
            i += 1;
            while i < lines.len() && !lines[i].starts_with("});") {
                object.push_str(lines[i]);
                object.push('\n');
                i += 1;
            }
            if ident.is_empty() {
                ident = object
                    .lines()
                    .find_map(|l| l.trim().strip_prefix("fn:"))
                    .map(|s| s.trim().trim_end_matches(',').to_owned())
                    .unwrap_or_default();
            }
            if !ident.is_empty() {
                out.push((ident, object));
            }
        }
        i += 1;
    }
    out
}

/// A field of a declaration object: the rest of its line, or the whole `[...]` list.
fn field(object: &str, key: &str) -> Option<String> {
    for line in object.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix(key).and_then(|r| r.strip_prefix(':')) {
            if rest.trim_start().starts_with('[') && !rest.contains(']') {
                let start = object.find(line)?;
                let tail = &object[start + key.len() + 1..];
                return Some(tail[..tail.find(']').map_or(tail.len(), |e| e + 1)].to_owned());
            }
            return Some(rest.to_owned());
        }
    }
    None
}

/// The resources of a complete copy: its scriptlets, which only default lists may run, and
/// its stand-ins (FLT-15, FLT-16, FLT-13). Never panics on what it reads.
pub fn convert(copy: &Path) -> Vec<Resource> {
    let mut functions = BTreeMap::new();
    let mut alias_of = BTreeMap::new();
    let mut decls = Vec::new();
    let js = copy.join("js");
    let mut stack = vec![js];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
                continue;
            }
            if path.extension().and_then(|e| e.to_str()) != Some("js")
                || path.file_name() == Some(std::ffi::OsStr::new("redirect-resources.js"))
            {
                continue;
            }
            let Ok(bytes) = std::fs::read(&path) else {
                continue;
            };
            let text = String::from_utf8_lossy(&bytes).replace("\r\n", "\n");
            functions.extend(blocks(&text));
            alias_of.extend(aliases(&text));
            decls.extend(declarations(&text));
        }
    }
    let body = |ident: &str| -> Option<&String> {
        let mut name = ident;
        for _ in 0..4 {
            if let Some(b) = functions.get(name) {
                return Some(b);
            }
            name = alias_of.get(name)?;
        }
        None
    };
    let names: BTreeMap<String, String> = decls
        .iter()
        .filter_map(|(ident, object)| {
            Some((
                ident.clone(),
                quoted(&field(object, "name")?).into_iter().next()?,
            ))
        })
        .collect();
    let mut out = Vec::new();
    let mut taken = BTreeSet::new();
    for (ident, object) in &decls {
        let (Some(name), Some(src)) = (names.get(ident), body(ident)) else {
            continue;
        };
        if !taken.insert(name.clone()) {
            continue;
        }
        let dependencies = field(object, "dependencies")
            .map(|d| {
                d.trim_matches(|c: char| c == '[' || c == ']' || c == ',' || c.is_whitespace())
                    .split(',')
                    // An identifier names a declaration; older declarations quote the name.
                    .filter_map(|s| {
                        let s = s.trim();
                        names
                            .get(s)
                            .cloned()
                            .or_else(|| quoted(s).into_iter().next())
                    })
                    .collect()
            })
            .unwrap_or_default();
        let kind = if name.ends_with(".fn") {
            MimeType::FnJavascript
        } else {
            MimeType::ApplicationJavascript
        };
        let trusted = field(object, "requiresTrust").is_some_and(|v| v.trim().starts_with("true"));
        out.push(Resource {
            name: name.clone(),
            aliases: field(object, "aliases")
                .map(|a| quoted(&a))
                .unwrap_or_default(),
            kind: ResourceType::Mime(kind),
            content: base64::engine::general_purpose::STANDARD.encode(src),
            dependencies,
            permission: if trusted {
                SCRIPTLETS | TRUSTED
            } else {
                SCRIPTLETS
            },
        });
    }
    if let Ok(index) = std::fs::read(copy.join(STAND_IN_INDEX)) {
        let index = String::from_utf8_lossy(&index);
        for (name, aliases) in stand_in_aliases(&index) {
            if !is_plain_name(&name) || taken.contains(&name) {
                continue;
            }
            let Ok(bytes) = std::fs::read(copy.join(STAND_IN_DIR).join(&name)) else {
                continue;
            };
            out.push(Resource {
                kind: ResourceType::Mime(MimeType::from_extension(&name)),
                name,
                aliases,
                content: base64::engine::general_purpose::STANDARD.encode(bytes),
                dependencies: vec![],
                permission: PermissionMask::default(),
            });
        }
    }
    out
}

#[cfg(test)]
pub(crate) mod tests {
    use std::cell::RefCell;

    use super::*;

    /// Synthetic files in uBlock Origin's layout (none of its code is in this repository).
    pub(crate) fn fixture() -> Vec<(&'static str, &'static str)> {
        vec![
            (
                "js/resources/scriptlets.js",
                "import './set-constant.js';\nimport './shared.js';\nimport { registerScriptlet } from './base.js';\n\nfunction noWindowOpen() {\n    window.open = () => null;\n}\nregisterScriptlet(noWindowOpen, {\n    name: 'no-window-open.js',\n    aliases: [ 'nowoif.js', 'window.open-defuser.js' ],\n    dependencies: [\n        safeSelf,\n    ],\n});\n\nbuiltinScriptlets.push({\n    name: 'trusted-set.js',\n    requiresTrust: true,\n    fn: trustedSet,\n    dependencies: [\n        'safe-self.fn',\n    ],\n});\nfunction trustedSet(a) {\n    window[a] = 1;\n}\n",
            ),
            (
                "js/resources/set-constant.js",
                "import { safeSelf } from './safe-self.js';\n\nexport function setConstant(chain, value) {\n    const safe = safeSelf();\n    window[chain] = value;\n}\nregisterScriptlet(setConstant, {\n    name: 'set-constant.js',\n    aliases: [ 'set.js' ],\n    dependencies: [ safeSelf ],\n});\n",
            ),
            (
                "js/resources/safe-self.js",
                "export function safeSelf() {\n    return {};\n}\nregisterScriptlet(safeSelf, {\n    name: 'safe-self.fn',\n});\n",
            ),
            (
                "js/resources/base.js",
                "export function registerScriptlet() {\n}\n",
            ),
            (
                "js/resources/shared.js",
                "import { JSONPath as __JSONPath__ } from '../jsonpath.js';\nexport const JSONPath = __JSONPath__;\nregisterScriptlet(JSONPath, {\n    name: 'jsonpath.fn',\n});\n",
            ),
            (
                "js/jsonpath.js",
                "export class JSONPath {\n    query() { return []; }\n}\n",
            ),
            (
                "js/redirect-resources.js",
                "export default new Map([\n    [ 'noop.js', {\n        alias: [ 'noopjs', 'abp-resource:blank-js' ],\n        data: 'text',\n    } ],\n    [ 'googlesyndication_adsbygoogle.js', {\n        alias: 'googlesyndication.com/adsbygoogle.js',\n    } ],\n    [ '1x1.gif', {\n        alias: '1x1-transparent.gif',\n        data: 'blob',\n    } ],\n]);\n",
            ),
            ("web_accessible_resources/noop.js", "(function() {})();\n"),
            (
                "web_accessible_resources/googlesyndication_adsbygoogle.js",
                "window.adsbygoogle = { loaded: true, push() {} };\n",
            ),
            (
                "web_accessible_resources/1x1.gif",
                "GIF89a\u{1}\u{0}\u{1}\u{0}",
            ),
        ]
    }

    pub(crate) const TAG: &str = "1.78.2";

    /// Serves the fixture at `CDN<tag>/src/<path>`, recording each URL asked for.
    pub(crate) struct Cdn {
        pub files: BTreeMap<String, Vec<u8>>,
        pub fail: Option<String>,
        pub asked: RefCell<Vec<String>>,
    }

    impl Cdn {
        pub fn new(tag: &str) -> Self {
            Self {
                files: fixture()
                    .into_iter()
                    .map(|(p, t)| (format!("{CDN}{tag}/src/{p}"), t.as_bytes().to_vec()))
                    .collect(),
                fail: None,
                asked: RefCell::new(Vec::new()),
            }
        }
    }

    impl Downloader for Cdn {
        fn fetch(&self, url: &str, _etag: Option<&str>, _max: u64) -> Result<Fetched, NetError> {
            self.asked.borrow_mut().push(url.to_owned());
            if self.fail.as_deref().is_some_and(|f| url.ends_with(f)) {
                return Err(NetError::Status(503));
            }
            self.files
                .get(url)
                .map(|b| Fetched::Body {
                    bytes: b.clone(),
                    etag: None,
                })
                .ok_or(NetError::Status(404))
        }
    }

    #[test]
    fn flt_15_the_newest_release_is_the_first_tag_of_digits_and_dots() {
        let json = r#"{"versions":[{"version":"1.78.3b3"},{"version":"1.78.3rc1"},{"version":"1.78.2"},{"version":"1.78.1"}]}"#;
        assert_eq!(newest_release(json), Some("1.78.2".into()));
        assert_eq!(
            newest_release(r#"{"versions":[{"version":"1..2"},{"version":".1"}]}"#),
            None
        );
        assert_eq!(newest_release("not json"), None);
        assert_eq!(newest_release(r#"{"versions":[]}"#), None);
    }

    #[test]
    fn flt_15_a_copy_holds_every_reached_module_and_every_named_stand_in() {
        let dir = tempfile::tempdir().expect("tempdir");
        let cdn = Cdn::new(TAG);
        let copy = fetch_copy(dir.path(), &cdn, TAG).expect("copy");
        assert_eq!(copy, dir.path().join("ubo").join(TAG));
        let mut asked: Vec<String> = cdn
            .asked
            .borrow()
            .iter()
            .map(|u| u.trim_start_matches(&format!("{CDN}{TAG}/src/")).to_owned())
            .collect();
        asked.sort();
        let mut expected: Vec<String> = fixture().into_iter().map(|(p, _)| p.to_owned()).collect();
        expected.sort();
        assert_eq!(asked, expected, "every file once, nothing else");
        assert!(copy.join("js/jsonpath.js").exists());
        assert_eq!(
            current_copy(dir.path()),
            Some((TAG.to_owned(), copy.clone()))
        );
        // The same tag again downloads nothing.
        let again = Cdn::new(TAG);
        fetch_copy(dir.path(), &again, TAG).expect("again");
        assert!(again.asked.borrow().is_empty());
    }

    #[test]
    fn flt_15_a_failed_file_keeps_the_last_complete_copy() {
        let dir = tempfile::tempdir().expect("tempdir");
        fetch_copy(dir.path(), &Cdn::new(TAG), TAG).expect("first");
        let mut next = Cdn::new("1.79.0");
        next.fail = Some("googlesyndication_adsbygoogle.js".into());
        assert!(fetch_copy(dir.path(), &next, "1.79.0").is_err());
        assert_eq!(
            current_copy(dir.path()).map(|(t, _)| t),
            Some(TAG.to_owned()),
            "the old copy stays"
        );
        assert!(
            !dir.path().join("ubo/.staging-1.79.0").exists(),
            "staging removed"
        );
        assert!(!dir.path().join("ubo/1.79.0").exists());
        // A complete newer copy replaces it and the old one is deleted.
        fetch_copy(dir.path(), &Cdn::new("1.79.0"), "1.79.0").expect("newer");
        assert_eq!(
            current_copy(dir.path()).map(|(t, _)| t),
            Some("1.79.0".to_owned())
        );
        assert!(!dir.path().join("ubo").join(TAG).exists());
        // An incomplete folder is never used.
        std::fs::create_dir_all(dir.path().join("ubo/9.9.9")).expect("dir");
        assert_eq!(
            current_copy(dir.path()).map(|(t, _)| t),
            Some("1.79.0".to_owned())
        );
    }

    #[test]
    fn flt_15_imports_outside_the_scripts_folder_and_bad_tags_are_refused() {
        assert_eq!(
            resolve("js/resources/a.js", "./b.js"),
            Some("js/resources/b.js".into())
        );
        assert_eq!(
            resolve("js/resources/a.js", "../c.js"),
            Some("js/c.js".into())
        );
        assert_eq!(resolve("js/resources/a.js", "../../../x.js"), None);
        assert_eq!(
            resolve("js/resources/a.js", "https://evil.example/x.js"),
            None
        );
        assert_eq!(resolve("js/resources/a.js", "./b.json"), None);
        let dir = tempfile::tempdir().expect("tempdir");
        assert!(fetch_copy(dir.path(), &Cdn::new("../x"), "../x").is_err());
        let names = stand_in_names("    [ '../../evil.js', {\n    [ 'ok.js', {\n");
        assert_eq!(names, vec!["ok.js".to_owned()]);
    }

    #[test]
    fn flt_15_flt_16_conversion_gives_scriptlets_for_default_lists_and_stand_ins() {
        let dir = tempfile::tempdir().expect("tempdir");
        let copy = fetch_copy(dir.path(), &Cdn::new(TAG), TAG).expect("copy");
        let resources = convert(&copy);
        let by_name: BTreeMap<&str, &Resource> =
            resources.iter().map(|r| (r.name.as_str(), r)).collect();
        let set = by_name["set-constant.js"];
        assert_eq!(set.aliases, vec!["set.js".to_owned()]);
        assert_eq!(set.dependencies, vec!["safe-self.fn".to_owned()]);
        // A dependency given by its quoted name, as older declarations write it.
        assert_eq!(
            by_name["trusted-set.js"].dependencies,
            vec!["safe-self.fn".to_owned()]
        );
        assert!(matches!(
            set.kind,
            ResourceType::Mime(MimeType::ApplicationJavascript)
        ));
        assert!(matches!(
            by_name["safe-self.fn"].kind,
            ResourceType::Mime(MimeType::FnJavascript)
        ));
        let decoded = |r: &Resource| {
            String::from_utf8(
                base64::engine::general_purpose::STANDARD
                    .decode(&r.content)
                    .expect("b64"),
            )
            .expect("utf8")
        };
        assert!(
            decoded(set).starts_with("function setConstant(chain, value) {"),
            "{}",
            decoded(set)
        );
        assert!(decoded(by_name["jsonpath.fn"]).starts_with("class JSONPath {"));
        assert_eq!(
            by_name["no-window-open.js"].aliases,
            vec!["nowoif.js".to_owned(), "window.open-defuser.js".to_owned()]
        );
        let stand_in = by_name["googlesyndication_adsbygoogle.js"];
        assert_eq!(
            stand_in.aliases,
            vec!["googlesyndication.com/adsbygoogle.js".to_owned()]
        );
        assert!(decoded(stand_in).contains("adsbygoogle"));
        assert!(matches!(
            by_name["1x1.gif"].kind,
            ResourceType::Mime(MimeType::ImageGif)
        ));
        assert!(
            !by_name.contains_key("registerScriptlet"),
            "only declared scriptlets"
        );
    }

    #[test]
    fn flt_15_conversion_survives_garbage() {
        let dir = tempfile::tempdir().expect("tempdir");
        let copy = dir.path().join("copy");
        std::fs::create_dir_all(copy.join("js/resources")).expect("dir");
        std::fs::write(
            copy.join("js/resources/scriptlets.js"),
            [0xff, 0xfe, b'{', b'\n'],
        )
        .expect("w");
        std::fs::write(
            copy.join("js/redirect-resources.js"),
            "[ 'missing.js', {\n alias: [ \n",
        )
        .expect("w");
        std::fs::write(
            copy.join("js/resources/x.js"),
            "registerScriptlet(\nfunction\nclass \nbuiltinScriptlets.push({\n",
        )
        .expect("w");
        assert!(convert(&copy).is_empty());
        assert!(convert(&dir.path().join("none")).is_empty());
    }
}
