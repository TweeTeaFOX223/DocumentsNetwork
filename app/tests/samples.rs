//! 公開データの自動取得を、このPCに立てた配布元の代わりのサーバーで確かめる。外部には接続しない。

mod common;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use axum::routing::get;
use axum::Router;
use documents_network::samples::{fetch, Format, Sample, Samples, State};
use documents_network::server::App;
use sha2::{Digest, Sha256};

const BODY: &str = "{\"Question\":\"犬の登録はどこでしますか。\",\"Answer\":\"市役所です。\",\"copyright\":\"環境省\"}\n\
                    {\"Question\":\"猫の登録は必要ですか。\",\"Answer\":\"必要ありません。\",\"copyright\":\"環境省\"}\n";

/// 配布元の代わりのサーバー。返すのは、URLの前半と、取得された回数。
fn distributor() -> (String, Arc<AtomicUsize>) {
    let count = Arc::new(AtomicUsize::new(0));
    let counter = count.clone();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    listener.set_nonblocking(true).unwrap();
    std::thread::spawn(move || {
        tokio::runtime::Runtime::new().unwrap().block_on(async move {
            let router = Router::new().route(
                "/data.jsonl",
                get(move || async move {
                    counter.fetch_add(1, Ordering::Relaxed);
                    BODY
                }),
            );
            axum::serve(tokio::net::TcpListener::from_std(listener).unwrap(), router).await.unwrap();
        });
    });
    (format!("http://{address}"), count)
}

fn sample(url: String) -> Sample {
    Sample {
        name: "faq",
        title: "FAQ",
        page: "",
        license: "",
        url,
        bytes: BODY.len() as u64,
        sha256: Some(Sha256::digest(BODY).iter().map(|b| format!("{b:02x}")).collect()),
        format: Format::JaGovFaqs,
    }
}

fn app(name: &str, sample: Sample) -> (App, std::path::PathBuf) {
    let store = std::env::temp_dir().join(format!("documents-network-samples-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&store);
    let mut app = common::app();
    assert!(app.collections.open_store(store.clone(), &app.tokenizer).is_empty());
    app.samples = Samples::new(vec![sample]);
    (app, store)
}

#[test]
fn 取得して登録し_登録済みなら取得しない() {
    let (server, count) = distributor();
    let (mut app, store) = app("ok", sample(format!("{server}/data.jsonl")));
    assert_eq!(app.samples.progress()[0].state, State::Waiting);
    fetch(&app);
    let progress = &app.samples.progress()[0];
    assert_eq!((progress.state, progress.received, &progress.message), (State::Ready, BODY.len() as u64, &None));
    let collection = app.collections.get("faq", &app.tokenizer).unwrap().unwrap();
    assert_eq!(collection.dataset.texts, ["犬の登録はどこでしますか。\n市役所です。", "猫の登録は必要ですか。\n必要ありません。"]);
    assert_eq!(collection.dataset.names, ["faq-0", "faq-1"]);
    assert!(store.join("faq/documents.csv").is_file());

    // 起動し直したときと同じ状態にする
    app.samples = Samples::new(vec![sample(format!("{server}/data.jsonl"))]);
    fetch(&app);
    assert_eq!(app.samples.progress()[0].state, State::Ready);
    assert_eq!(count.load(Ordering::Relaxed), 1);
    std::fs::remove_dir_all(store).unwrap();
}

#[test]
fn 内容の違うファイルと_取得できないファイルは登録しない() {
    let (server, _) = distributor();
    let url = format!("{server}/data.jsonl");
    let stopped = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
    for (name, sample, reason) in [
        ("hash", Sample { sha256: Some("0".repeat(64)), ..sample(url.clone()) }, "一致しません"),
        ("size", Sample { bytes: 10, ..sample(url.clone()) }, "一致しません"),
        ("large", Sample { bytes: 10, sha256: None, ..sample(url.clone()) }, "読み取れません"),
        ("missing", sample(format!("{server}/none")), "404"),
        ("stopped", sample(format!("http://{stopped}/data.jsonl")), "ダウンロードできません"),
    ] {
        let (app, store) = app(name, sample);
        fetch(&app);
        let progress = &app.samples.progress()[0];
        assert_eq!(progress.state, State::Failed, "{name}");
        assert!(progress.message.as_ref().unwrap().contains(reason), "{name}: {:?}", progress.message);
        assert!(app.collections.summary("faq").is_none(), "{name}");
        assert!(!store.exists(), "{name}");
    }
}
