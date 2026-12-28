//! The ad-block helper process (filter-lists C1): the shell runs each engine build in a copy of
//! the browser executable, which saves the engine to disk and reports the list rows.

use std::collections::BTreeSet;
use std::io::{Read, Write};

use browser_core::adblock::{self, AdBlocker, Fetch, Source, Verdict};
use browser_core::filters::FilterList;
use rusty_browser::helper::{self, Request};

/// Serves `body` for every request on a local port; returns the list's URL.
fn serve(body: &'static str) -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("addr").port();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut stream = stream;
            let mut buf = [0u8; 4096];
            let _ = stream.read(&mut buf);
            let reply = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nETag: \"v1\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(reply.as_bytes());
        }
    });
    format!("http://127.0.0.1:{port}/list.txt")
}

#[test]
fn flt_04_c1_a_refresh_in_the_helper_saves_the_engine_and_reports_the_list() {
    let exe = std::path::Path::new(env!("CARGO_BIN_EXE_rusty-browser"));
    let dir = tempfile::tempdir().expect("tempdir");
    let url = serve("||ads.example^\n##.ad-box\n");
    let request = Request::Refresh {
        dir: dir.path().to_owned(),
        now_ms: 1,
        lists: vec![FilterList {
            url: url.clone(),
            enabled: true,
        }],
        fetch: Fetch::MissingOnly,
        rebuild: false,
        paused: BTreeSet::new(),
    };
    let report = helper::refresh(exe, &request).expect("refresh");
    assert_eq!(report.rows.len(), 1);
    assert_eq!(report.rows[0].url, url);
    assert_eq!(report.rows[0].rules, Some(2));
    assert_eq!(report.rows[0].error, None);
    // The engine the helper saved is the one reported, and it blocks the list's host.
    let bytes = report.engine.expect("a new engine");
    assert_eq!(
        bytes,
        std::fs::read(dir.path().join(adblock::ENGINE_FILE)).expect("saved")
    );
    let mut blocker = AdBlocker::default();
    blocker.load(&bytes).expect("load");
    assert_eq!(
        blocker.check(
            "https://ads.example/a.js",
            Source::Document("https://news.example/"),
            "script"
        ),
        Verdict::Block
    );
    // A second refresh keeps the cached engine and sends no bytes back.
    let again = helper::refresh(exe, &request).expect("again");
    assert!(again.engine.is_none());
    assert_eq!(again.rows, report.rows);
}

#[test]
fn flt_17_c1_the_helper_writes_a_new_companion_generation_after_a_refresh() {
    let exe = std::path::Path::new(env!("CARGO_BIN_EXE_rusty-browser"));
    let dir = tempfile::tempdir().expect("tempdir");
    let lists = vec![FilterList {
        url: serve("news.example##.promo\n"),
        enabled: true,
    }];
    let refresh = Request::Refresh {
        dir: dir.path().to_owned(),
        now_ms: 1,
        lists: lists.clone(),
        fetch: Fetch::MissingOnly,
        rebuild: false,
        paused: BTreeSet::new(),
    };
    let first = helper::refresh(exe, &refresh)
        .expect("refresh")
        .companion
        .expect("a first generation");
    let request = Request::Companion {
        dir: dir.path().to_owned(),
        lists,
        paused: BTreeSet::from(["paused.example".to_owned()]),
    };
    let next = helper::companion(exe, &request).expect("companion");
    assert_ne!(next, first);
    let manifest = std::fs::read_to_string(next.join("manifest.json")).expect("manifest");
    assert!(manifest.contains("paused.example"), "{manifest}");
}
