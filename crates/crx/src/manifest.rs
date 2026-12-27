//! What the browser needs from an extension's `manifest.json` (EXT-11, EXTM-01, EXTP-02).

use std::path::Path;

use serde_json::Value;

use crate::CrxError;

/// The manifest fields the browser shows or uses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManifestInfo {
    pub name: String,
    pub version: String,
    pub manifest_version: u64,
    /// The toolbar popup page, relative to the extension folder.
    pub popup: Option<String>,
    pub options_page: Option<String>,
}

/// Read `manifest.json` from an extension folder, with `__MSG_…__` names resolved from the
/// default locale.
pub fn read(dir: &Path) -> Result<ManifestInfo, CrxError> {
    let manifest = read_json(&dir.join("manifest.json")).ok_or(CrxError::Manifest)?;
    let messages = manifest
        .get("default_locale")
        .and_then(Value::as_str)
        .filter(|l| !l.contains(['/', '\\', '.']))
        .and_then(|locale| read_json(&dir.join("_locales").join(locale).join("messages.json")));
    let text = |key: &str| manifest.get(key).and_then(Value::as_str).map(str::to_owned);
    let name = text("name").ok_or(CrxError::Manifest)?;
    let version = text("version").ok_or(CrxError::Manifest)?;
    let popup = ["action", "browser_action", "page_action"]
        .iter()
        .find_map(|k| {
            manifest
                .get(*k)?
                .get("default_popup")?
                .as_str()
                .map(str::to_owned)
        });
    let options_page = text("options_page").or_else(|| {
        manifest
            .get("options_ui")?
            .get("page")?
            .as_str()
            .map(str::to_owned)
    });
    Ok(ManifestInfo {
        name: localize(&name, messages.as_ref()),
        version,
        manifest_version: manifest
            .get("manifest_version")
            .and_then(Value::as_u64)
            .unwrap_or(2),
        popup: popup.filter(|p| !p.is_empty()),
        options_page: options_page.filter(|p| !p.is_empty()),
    })
}

/// Parse a JSON file, tolerating a UTF-8 byte-order mark.
pub fn read_json(path: &Path) -> Option<Value> {
    let bytes = std::fs::read(path).ok()?;
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes);
    serde_json::from_slice(bytes).ok()
}

/// Resolve `__MSG_key__` against a locale's messages, matching keys case-insensitively as
/// Chrome does. Unknown keys leave the text unchanged.
fn localize(text: &str, messages: Option<&Value>) -> String {
    let Some(key) = text
        .strip_prefix("__MSG_")
        .and_then(|t| t.strip_suffix("__"))
    else {
        return text.to_owned();
    };
    messages
        .and_then(Value::as_object)
        .and_then(|m| m.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)))
        .and_then(|(_, v)| v.get("message")?.as_str())
        .map_or_else(|| text.to_owned(), str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(files: &[(&str, &str)]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("tempdir");
        for (name, content) in files {
            let path = dir.path().join(name);
            std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
            std::fs::write(path, content).expect("write");
        }
        dir
    }

    #[test]
    fn ext_11_reads_name_version_and_popup() {
        let dir = folder(&[(
            "manifest.json",
            r#"{"manifest_version":3,"name":"Ad Shield","version":"2.0.1","action":{"default_popup":"ui/popup.html"},"options_ui":{"page":"opts.html"}}"#,
        )]);
        let info = read(dir.path()).expect("manifest");
        assert_eq!(info.name, "Ad Shield");
        assert_eq!(info.version, "2.0.1");
        assert_eq!(info.manifest_version, 3);
        assert_eq!(info.popup.as_deref(), Some("ui/popup.html"));
        assert_eq!(info.options_page.as_deref(), Some("opts.html"));
    }

    #[test]
    fn ext_11_resolves_msg_names_from_the_default_locale_case_insensitively() {
        let dir = folder(&[
            (
                "manifest.json",
                "\u{feff}{\"name\":\"__MSG_extName__\",\"version\":\"1\",\"default_locale\":\"en\"}",
            ),
            (
                "_locales/en/messages.json",
                r#"{"EXTNAME":{"message":"uBlock Origin Lite"}}"#,
            ),
        ]);
        assert_eq!(
            read(dir.path()).expect("manifest").name,
            "uBlock Origin Lite"
        );
        let missing = folder(&[("manifest.json", r#"{"name":"__MSG_x__","version":"1"}"#)]);
        assert_eq!(read(missing.path()).expect("manifest").name, "__MSG_x__");
    }

    #[test]
    fn ext_11_a_missing_or_broken_manifest_is_refused() {
        assert_eq!(read(folder(&[]).path()), Err(CrxError::Manifest));
        assert_eq!(
            read(folder(&[("manifest.json", "{")]).path()),
            Err(CrxError::Manifest)
        );
        assert_eq!(
            read(folder(&[("manifest.json", r#"{"name":"x"}"#)]).path()),
            Err(CrxError::Manifest)
        );
    }
}
