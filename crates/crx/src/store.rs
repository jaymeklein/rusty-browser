//! Chrome Web Store links and downloads (EXT-01, EXT-02, EXT-03, EXT-04).

use url::Url;

use crate::{CrxError, ExtensionId};

/// The extension ID a store detail page shows, for the "Add to Rusty Browser" entry (EXT-01).
/// Accepts `https://chromewebstore.google.com/detail/<slug>/<id>`, `…/detail/<id>`, and the
/// legacy `https://chrome.google.com/webstore/detail/<slug>/<id>`.
pub fn id_from_store_page(url: &Url) -> Option<ExtensionId> {
    if url.scheme() != "https" || url.port().is_some() {
        return None;
    }
    let segments: Vec<&str> = url.path_segments()?.filter(|s| !s.is_empty()).collect();
    let rest = match (url.host_str()?, segments.as_slice()) {
        ("chromewebstore.google.com", ["detail", rest @ ..]) => rest,
        ("chrome.google.com", ["webstore", "detail", rest @ ..]) => rest,
        _ => return None,
    };
    match rest {
        [id] | [_, id] => ExtensionId::parse(id).ok(),
        _ => None,
    }
}

/// The extension an "Install from Chrome Web Store…" entry names: a store URL or a bare ID
/// (EXT-02). Anything else is refused (EXT-03).
pub fn parse_store_input(text: &str) -> Result<ExtensionId, CrxError> {
    let text = text.trim();
    if let Ok(id) = ExtensionId::parse(text) {
        return Ok(id);
    }
    Url::parse(text)
        .ok()
        .as_ref()
        .and_then(id_from_store_page)
        .ok_or(CrxError::NotStoreInput)
}

/// Where the package is downloaded from (EXT-04). `prodversion` is the WebView2 runtime version.
pub fn download_url(id: &ExtensionId, prodversion: &str) -> String {
    let version: String = prodversion
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.')
        .collect();
    format!(
        "https://clients2.google.com/service/update2/crx?response=redirect&prodversion={version}\
         &acceptformat=crx2,crx3&x=id%3D{id}%26uc"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const UBOL: &str = "ddkjiahejlhfcafbddmgiahcphecmpfh";

    fn page(url: &str) -> Option<String> {
        id_from_store_page(&Url::parse(url).expect("url")).map(|id| id.to_string())
    }

    #[test]
    fn ext_01_recognizes_store_detail_pages() {
        let want = Some(UBOL.to_owned());
        assert_eq!(
            page(&format!(
                "https://chromewebstore.google.com/detail/ublock-origin-lite/{UBOL}"
            )),
            want
        );
        assert_eq!(
            page(&format!("https://chromewebstore.google.com/detail/{UBOL}")),
            want
        );
        assert_eq!(
            page(&format!(
                "https://chromewebstore.google.com/detail/x/{UBOL}?hl=en&pli=1"
            )),
            want
        );
        assert_eq!(
            page(&format!(
                "https://chrome.google.com/webstore/detail/x/{UBOL}"
            )),
            want
        );
        assert_eq!(page("https://chromewebstore.google.com/"), None);
        assert_eq!(
            page("https://chromewebstore.google.com/category/extensions"),
            None
        );
        assert_eq!(page(&format!("https://evil.example/detail/x/{UBOL}")), None);
        assert_eq!(
            page(&format!("http://chromewebstore.google.com/detail/x/{UBOL}")),
            None
        );
        assert_eq!(
            page(&format!(
                "https://chromewebstore.google.com/detail/a/b/{UBOL}"
            )),
            None
        );
    }

    #[test]
    fn ext_02_accepts_store_urls_with_queries_and_bare_ids() {
        for input in [
            format!("https://chromewebstore.google.com/detail/ublock-origin-lite/{UBOL}"),
            format!("https://chromewebstore.google.com/detail/{UBOL}?utm_source=x"),
            format!("https://chrome.google.com/webstore/detail/ublock-origin-lite/{UBOL}?hl=de"),
            format!("  {UBOL}  "),
        ] {
            assert_eq!(
                parse_store_input(&input).map(|id| id.to_string()),
                Ok(UBOL.to_owned()),
                "{input}"
            );
        }
    }

    #[test]
    fn ext_03_refuses_anything_else() {
        for input in [
            "",
            "ublock",
            "https://addons.mozilla.org/x",
            "https://chromewebstore.google.com/detail/x/notanid",
        ] {
            assert_eq!(
                parse_store_input(input),
                Err(CrxError::NotStoreInput),
                "{input}"
            );
        }
        assert_eq!(
            CrxError::NotStoreInput.to_string(),
            "Not a Chrome Web Store extension link or ID"
        );
    }

    #[test]
    fn ext_04_download_url_names_the_id_and_runtime_version() {
        let id = ExtensionId::parse(UBOL).expect("id");
        assert_eq!(
            download_url(&id, "159.0.4402.78"),
            "https://clients2.google.com/service/update2/crx?response=redirect&prodversion=159.0.4402.78\
             &acceptformat=crx2,crx3&x=id%3Dddkjiahejlhfcafbddmgiahcphecmpfh%26uc"
        );
        assert!(download_url(&id, "159.0 canary&x=1").contains("prodversion=159.0&"));
    }
}
