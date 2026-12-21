//! APIでのデータの登録(コレクション)を、HTTPのリクエストを通して確かめる。

mod common;

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;

use axum::body::{to_bytes, Body};
use axum::extract::ConnectInfo;
use axum::http::{Request, StatusCode};
use axum::Router;
use documents_network::collection;
use documents_network::server::{router, Access, App};
use serde_json::{json, Value};
use tower::ServiceExt;

/// このPC(127.0.0.1)と、ほかのPC(192.168.0.10)
const LOCAL: &str = "127.0.0.1:50000";
const REMOTE: &str = "192.168.0.10:50000";

struct Server {
    router: Router,
    app: Arc<App>,
    store: PathBuf,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.store);
    }
}

fn server(name: &str, token: Option<&str>) -> Server {
    let store = std::env::temp_dir()
        .join(format!("documents-network-collections-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&store);
    open(store, token, collection::DEFAULT_MAX_LOADED)
}

/// `store`に保存してあるコレクションを使うサーバー(起動し直したときと同じ)。
fn open(store: PathBuf, token: Option<&str>, max_loaded: usize) -> Server {
    let mut app = common::app();
    app.collections.set_max_loaded(max_loaded);
    let problems = app.collections.open_store(store.clone(), &app.tokenizer);
    assert!(problems.is_empty());
    app.write_token = token.map(str::to_owned);
    let app = Arc::new(app);
    Server { router: router(app.clone(), Access::default()), app, store }
}

struct Reply {
    status: StatusCode,
    body: Value,
}

impl Server {
    /// `from`から送ったものとして処理する。
    async fn send(&self, from: &str, mut request: Request<Body>) -> Reply {
        request.extensions_mut().insert(ConnectInfo(from.parse::<SocketAddr>().unwrap()));
        let response = self.router.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        Reply { status, body: serde_json::from_slice(&bytes).unwrap_or(Value::Null) }
    }

    async fn call(
        &self,
        method: &str,
        path: &str,
        from: &str,
        headers: &[(&str, &str)],
        body: Body,
    ) -> Reply {
        let mut builder = Request::builder().method(method).uri(path).header("host", "localhost:3000");
        for (name, value) in headers {
            builder = builder.header(*name, *value);
        }
        self.send(from, builder.body(body).unwrap()).await
    }

    async fn put_json(&self, name: &str, from: &str, body: Value) -> Reply {
        let path = format!("/api/v1/collections/{name}");
        self.call("PUT", &path, from, &[("content-type", "application/json")], body.to_string().into())
            .await
    }

    async fn get(&self, path: &str) -> Reply {
        self.call("GET", path, LOCAL, &[], Body::empty()).await
    }

    async fn post(&self, path: &str, body: Value) -> Reply {
        self.call("POST", path, LOCAL, &[("content-type", "application/json")], body.to_string().into())
            .await
    }
}

fn documents() -> Value {
    json!({ "documents": [
        { "name": "野球.txt", "text": "昨日の野球の試合は延長戦になった。", "category": "スポーツ" },
        { "name": "サッカー.txt", "text": "サッカーの試合で\n決勝点が入った。", "category": "スポーツ" },
        { "name": "カレー.txt", "text": "カレーの作り方を紹介する。", "category": "料理" },
    ]})
}

#[tokio::test]
async fn 登録したデータを検索でき再起動後も残り削除できる() {
    let server = server("flow", None);
    let reply = server.put_json("news", LOCAL, documents()).await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
    assert_eq!(reply.body["name"], "news");
    assert_eq!(reply.body["report"]["documents"], 3);
    assert_eq!(reply.body["report"]["format"], "json");
    assert!(server.store.join("news/documents.csv").is_file());

    // 指定したコレクションだけを検索する
    let reply = server.post("/api/v1/search", json!({ "text": "野球の試合", "collection": "news" })).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["results"][0]["name"], "野球.txt");
    assert_eq!(reply.body["results"][0]["id"], 1);
    let reply = server.post("/api/v1/search", json!({ "text": "野球の試合" })).await;
    let names: Vec<&Value> = reply.body["results"].as_array().unwrap().iter().map(|r| &r["name"]).collect();
    assert!(!names.contains(&&json!("野球.txt")), "defaultは別のデータ: {names:?}");

    // 画面用のAPIと地図でも使える
    let reply = server
        .post(
            "/api/graph",
            json!({ "name": "q", "normalText": "サッカーの試合", "networkType": "KK",
                    "graphType": "KNN", "searchNum": "3", "collection": "news" }),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["nodes"][1]["fileName"], "サッカー.txt");
    let reply = server.get("/api/map?layout=PMDS&collection=news").await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["groupNames"], json!(["スポーツ", "料理"]));
    let reply = server.get("/api/map/documents/2?collection=news").await;
    assert_eq!(reply.body["text"], "サッカーの試合で\n決勝点が入った。");
    let reply = server.get("/api/dataset?collection=news").await;
    assert_eq!(reply.body["documents"], 3);

    // 一覧と詳細
    let reply = server.get("/api/v1/collections").await;
    let names: Vec<&str> =
        reply.body.as_array().unwrap().iter().map(|c| c["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["default", "news"]);
    assert_eq!(reply.body[0]["readOnly"], true);
    assert_eq!(reply.body[1]["documents"], 3);
    assert_eq!(reply.body[1]["loaded"], true);
    let reply = server.get("/api/v1/collections/news").await;
    assert_eq!(reply.body["report"]["categories"][0]["name"], "スポーツ");

    // 保存したデータを、次の起動で読み込む
    let mut reopened = common::app();
    assert!(reopened.collections.open_store(server.store.clone(), &reopened.tokenizer).is_empty());
    let news = reopened.collection(Some("news")).unwrap().unwrap();
    assert_eq!(news.dataset.texts[1], "サッカーの試合で\n決勝点が入った。");
    assert_eq!(news.dataset.categories.as_deref().unwrap(), ["スポーツ", "スポーツ", "料理"]);

    // 置き換えと削除
    let reply = server.put_json("news", LOCAL, json!({ "documents": [{ "text": "猫が鳴く" }] })).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(server.app.collection(Some("news")).unwrap().unwrap().dataset.names, ["1件目"]);
    let reply = server.call("DELETE", "/api/v1/collections/news", LOCAL, &[], Body::empty()).await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT);
    assert!(!server.store.join("news").exists());
    let reply = server.post("/api/v1/search", json!({ "text": "猫", "collection": "news" })).await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
    assert_eq!(reply.body["code"], "collection_not_found");
}

#[tokio::test]
async fn csvでも登録できる() {
    let server = server("csv", None);
    let csv = "\u{feff}name,text,category\r\na,\"犬が走る、\r\nそして止まる\",動物\r\nb,猫が鳴く,動物\r\n";
    let reply = server
        .call(
            "PUT",
            "/api/v1/collections/animals",
            LOCAL,
            &[("content-type", "text/csv; charset=utf-8")],
            csv.into(),
        )
        .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
    assert_eq!(reply.body["report"]["format"], "csv");
    let dataset = &server.app.collection(Some("animals")).unwrap().unwrap().dataset;
    assert_eq!(dataset.texts[0], "犬が走る、\r\nそして止まる");
}

#[tokio::test]
async fn 登録を許可する相手を制限する() {
    let server = server("remote", None);
    let reply = server.put_json("news", REMOTE, documents()).await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    assert_eq!(reply.body["code"], "write_not_allowed");
    let reply = server.call("DELETE", "/api/v1/collections/news", REMOTE, &[], Body::empty()).await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    // 読み取りはできる
    assert_eq!(server.get("/api/v1/collections").await.status, StatusCode::OK);

    // IPv6で表したこのPCは許可する
    let reply = server.put_json("news", "[::ffff:127.0.0.1]:50000", documents()).await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);

    let server = server_with_token();
    let path = "/api/v1/collections/news";
    let json = ("content-type", "application/json");
    let body = || Body::from(documents().to_string());
    let reply = server.call("PUT", path, REMOTE, &[json], body()).await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    let reply = server.call("PUT", path, REMOTE, &[json, ("authorization", "Bearer wrong")], body()).await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    let reply = server.call("PUT", path, REMOTE, &[json, ("authorization", "Bearer secret")], body()).await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
    // このPCからでもトークンが必要(リバースプロキシを通ると、ほかのPCもこのPCに見えるため)
    for headers in [&[json][..], &[json, ("authorization", "Bearer wrong")]] {
        let reply = server.call("PUT", path, LOCAL, headers, body()).await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN);
        assert_eq!(server.call("DELETE", path, LOCAL, headers, Body::empty()).await.status, StatusCode::FORBIDDEN);
    }
    let reply = server.call("PUT", path, LOCAL, &[json, ("authorization", "Bearer secret")], body()).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
}

fn server_with_token() -> Server {
    server("token", Some("secret"))
}

#[tokio::test]
async fn 誤った登録は種類の分かるエラーになる() {
    let server = server("errors", None);
    let cases = [
        ("default", documents(), 409, "read_only_collection"),
        ("News", documents(), 422, "invalid_parameter"),
        ("con", documents(), 422, "invalid_parameter"),
        ("news", json!({ "documents": [] }), 422, "invalid_data"),
        ("news", json!({ "documents": [{ "title": "a", "text": "b" }] }), 422, "invalid_parameter"),
        ("news", json!({ "docs": [] }), 422, "invalid_parameter"),
    ];
    for (name, body, status, code) in cases {
        let reply = server.put_json(name, LOCAL, body.clone()).await;
        assert_eq!(reply.status.as_u16(), status, "{name} {body}: {}", reply.body);
        assert_eq!(reply.body["code"], code, "{name} {body}");
    }
    let reply = server
        .call(
            "PUT",
            "/api/v1/collections/news",
            LOCAL,
            &[("content-type", "text/csv")],
            "name,text\na,b\nc,d,e\n".into(),
        )
        .await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(reply.body["detail"].as_str().unwrap().contains("3行目"), "{}", reply.body);
    let reply = server
        .call("PUT", "/api/v1/collections/news", LOCAL, &[("content-type", "application/json")], "{".into())
        .await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST);
    assert_eq!(reply.body["code"], "invalid_json");
    let reply = server
        .call("PUT", "/api/v1/collections/news", LOCAL, &[("content-type", "text/plain")], "x".into())
        .await;
    assert_eq!(reply.status, StatusCode::UNSUPPORTED_MEDIA_TYPE);
    let reply = server.call("DELETE", "/api/v1/collections/default", LOCAL, &[], Body::empty()).await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    let reply = server.call("DELETE", "/api/v1/collections/none", LOCAL, &[], Body::empty()).await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
    assert_eq!(server.get("/api/v1/collections/none").await.status, StatusCode::NOT_FOUND);
    assert_eq!(server.get("/api/map?collection=none").await.status, StatusCode::NOT_FOUND);
    assert!(!server.store.join("news").exists(), "失敗した登録は保存しない");
}

#[tokio::test]
async fn 登録は8mbを超えても64mbまで受け付ける() {
    let server = server("large", None);
    let text = "あ".repeat(1024 * 1024); // 3MB
    let documents: Vec<Value> = (0..4).map(|i| json!({ "name": format!("{i}"), "text": text })).collect();
    let reply = server.put_json("large", LOCAL, json!({ "documents": documents })).await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);

    let too_large = "a".repeat(65 * 1024 * 1024);
    let reply = server
        .call("PUT", "/api/v1/collections/large", LOCAL, &[("content-type", "text/csv")], too_large.into())
        .await;
    assert_eq!(reply.status, StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(reply.body["code"], "payload_too_large");
    // ほかのAPIの上限は8MBのまま
    let reply = server.post("/api/v1/search", json!({ "text": "a".repeat(9 * 1024 * 1024) })).await;
    assert_eq!(reply.status, StatusCode::PAYLOAD_TOO_LARGE);
}

#[tokio::test]
async fn 使われたときに読み込み上限を超えたら外す() {
    let server = server("lazy", None);
    for name in ["a", "b", "c"] {
        let reply = server.put_json(name, LOCAL, documents()).await;
        assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
    }
    let loaded = |reply: &Reply| -> Vec<String> {
        reply.body.as_array().unwrap().iter()
            .filter(|c| c["loaded"] == true && c["readOnly"] == false)
            .map(|c| c["name"].as_str().unwrap().to_owned())
            .collect()
    };
    assert_eq!(loaded(&server.get("/api/v1/collections").await), ["b", "c"]);

    // 起動し直すと、概要だけを読む。一覧、詳細、データの概要では読み込まない
    let store = server.store.clone();
    std::mem::forget(server); // 保存先を消さない
    let server = open(store, None, 1);
    let reply = server.get("/api/v1/collections").await;
    assert_eq!(loaded(&reply), Vec::<String>::new());
    assert_eq!(reply.body[1]["documents"], 3);
    assert_eq!(server.get("/api/v1/collections/a").await.body["report"]["documents"], 3);
    assert_eq!(server.get("/api/dataset?collection=a").await.body["documents"], 3);
    assert_eq!(loaded(&server.get("/api/v1/collections").await), Vec::<String>::new());

    // 検索すると読み込み、上限(1個)を超えたら古いものを外す
    let reply = server.post("/api/v1/search", json!({ "text": "野球の試合", "collection": "a" })).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["results"][0]["name"], "野球.txt");
    assert_eq!(loaded(&server.get("/api/v1/collections").await), ["a"]);
    let reply = server.get("/api/map/documents/3?collection=b").await;
    assert_eq!(reply.body["name"], "カレー.txt");
    assert_eq!(loaded(&server.get("/api/v1/collections").await), ["b"]);
    // defaultは常にメモリにある
    let reply = server.post("/api/v1/search", json!({ "text": "野球の試合" })).await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(loaded(&server.get("/api/v1/collections").await), ["b"]);

    // 外したコレクションのファイルが壊れていたら、検索したときに500で知らせる
    std::fs::write(server.store.join("c").join("documents.csv"), "name\nだけ\n").unwrap();
    let reply = server.post("/api/v1/search", json!({ "text": "野球", "collection": "c" })).await;
    assert_eq!(reply.status, StatusCode::INTERNAL_SERVER_ERROR, "{}", reply.body);
    assert!(reply.body["detail"].as_str().unwrap().contains("コレクションcを読み込めません"), "{}", reply.body);
}
