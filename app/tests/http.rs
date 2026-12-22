//! 外部アプリ向けのAPIと接続の制限を、HTTPのリクエストを通して確かめる。

mod common;

use std::sync::Arc;

use axum::body::{to_bytes, Body};
use axum::http::{HeaderMap, HeaderValue, Request, StatusCode};
use documents_network::server::{router, Access};
use serde_json::{json, Value};
use tower::ServiceExt;

struct Reply {
    status: StatusCode,
    headers: HeaderMap,
    body: Value,
}

fn request(method: &str, path: &str) -> axum::http::request::Builder {
    Request::builder()
        .method(method)
        .uri(path)
        .header("host", "localhost:3000")
        .header("content-type", "application/json")
}

async fn send(request: Request<Body>) -> Reply {
    let access = Access {
        hosts: vec!["my-pc".to_owned()],
        origins: vec![HeaderValue::from_static("https://app.example")],
    };
    let response = router(Arc::new(common::app()), access).oneshot(request).await.unwrap();
    let (parts, body) = response.into_parts();
    let bytes = to_bytes(body, usize::MAX).await.unwrap();
    Reply {
        status: parts.status,
        headers: parts.headers,
        body: serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    }
}

async fn get(path: &str) -> Reply {
    send(request("GET", path).body(Body::empty()).unwrap()).await
}

async fn post(path: &str, body: Value) -> Reply {
    send(request("POST", path).body(Body::from(body.to_string())).unwrap()).await
}

/// エラーがRFC 9457の形式であることを確かめる。
fn assert_problem(reply: &Reply, status: u16, code: &str) {
    assert_eq!(reply.status.as_u16(), status, "{}", reply.body);
    let content_type = reply.headers["content-type"].to_str().unwrap();
    assert!(content_type.starts_with("application/problem+json"));
    assert_eq!(reply.body["type"], "about:blank");
    assert_eq!(reply.body["status"], status);
    assert_eq!(reply.body["code"], code);
    assert!(!reply.body["title"].as_str().unwrap().is_empty());
    assert!(!reply.body["detail"].as_str().unwrap().is_empty());
}

#[tokio::test]
async fn 文書以外のグラフを配置できる() {
    let list = get("/api/study").await;
    assert_eq!(list.status, 200);
    let lesmis = list.body.as_array().unwrap().iter().find(|sample| sample["name"] == "lesmis").unwrap();
    assert_eq!((&lesmis["nodes"], &lesmis["edges"]), (&json!(77), &json!(254)));

    let reply = post("/api/study", json!({ "sample": "lesmis", "layout": "KKCE", "seed": 1 })).await;
    assert_eq!(reply.status, 200);
    assert_eq!(reply.body["nodes"].as_array().unwrap().len(), 77);
    assert_eq!(reply.body["edges"].as_array().unwrap().len(), 254);

    let reply = post("/api/study", json!({ "edges": "a b\nb c\nx y", "layout": "TFDP" })).await;
    assert_eq!((reply.status.as_u16(), &reply.body["dropped"]), (200, &json!(2)));
    let reply = post("/api/study", json!({ "edges": "a b", "layout": "KK" })).await;
    assert_eq!(reply.status, 400);
    assert!(reply.body["error"].as_str().unwrap().contains("3個以上"));
}

#[tokio::test]
async fn 稼働確認ができる() {
    let reply = get("/api/v1/health").await;
    assert_eq!(reply.status, 200);
    assert_eq!(reply.headers["content-type"], "application/json; charset=utf-8");
    assert_eq!(reply.body["status"], "ok");
    assert_eq!(reply.body["documents"], 40);
    // 意味のモデルを指定していないので、HYBRIDは使えない
    assert_eq!(reply.body["rankings"], json!(["TFIDF", "BM25"]));
}

#[tokio::test]
async fn 画面用のapiでデータの検証結果を返す() {
    let reply = get("/api/dataset").await;
    assert_eq!(reply.status, StatusCode::OK);
    for key in ["format", "formatLabel", "documents", "vocabulary", "generated", "categories"] {
        assert!(reply.body.get(key).is_some(), "{key}: {}", reply.body);
    }
    assert!(reply.body["warnings"].is_array());
}

#[tokio::test]
async fn 画面用のapiで貢献度の集まり方を返す() {
    let reply = post("/api/concentration", json!({ "normalText": "犬が走る", "searchNum": "10" })).await;
    assert_eq!(reply.status, 200, "{}", reply.body);
    let last = |key: &str| reply.body[key].as_array().unwrap().last().unwrap().as_f64().unwrap();
    assert_eq!((last("proposed"), last("baseline")), (1.0, 1.0));
    assert!(reply.body["proposed"][0].as_f64() >= reply.body["baseline"][0].as_f64());
    assert!(reply.body["documents"].as_u64().unwrap() <= 10);
    assert!(!reply.body["words"].as_array().unwrap().is_empty());

    for (change, message) in [
        (json!({ "normalText": "飛行機" }), "見つかりませんでした"),
        (json!({ "searchNum": "1" }), "searchNum"),
        (json!({ "excludeDocument": 0 }), "excludeDocument"),
        (json!({ "collection": "none" }), "none"),
    ] {
        let mut body = json!({ "normalText": "犬が走る", "searchNum": "10" });
        body.as_object_mut().unwrap().extend(change.as_object().unwrap().clone());
        let reply = post("/api/concentration", body).await;
        assert_eq!(reply.status, 400);
        assert!(reply.body["error"].as_str().unwrap().contains(message), "{}", reply.body);
    }
}

#[tokio::test]
async fn 文章だけで検索できる() {
    let reply = post("/api/v1/search", json!({ "text": "犬が走る" })).await;
    assert_eq!(reply.status, 200);
    let results = reply.body["results"].as_array().unwrap();
    assert!(!results.is_empty());
    for (i, result) in results.iter().enumerate() {
        assert_eq!(result["rank"], i + 1);
        assert_eq!(result["keyword"], result["contributions"][0]["word"]);
        assert!(result.get("text").is_none());
    }
    // 「犬 が 公園 で 走る」はdoc.txtの1行目にあたる
    assert_eq!(results[0]["id"], 1);
    assert_eq!(results[0]["name"], "文書 0.txt");
    assert!(reply.body["query"]["keyword"].is_string());
}

#[tokio::test]
async fn 件数は数値で指定しクエリ文書を数えない() {
    let body = json!({ "text": "犬が走る", "limit": 3, "includeText": true });
    let search = post("/api/v1/search", body.clone()).await;
    assert_eq!(search.body["results"].as_array().unwrap().len(), 3);
    assert_eq!(search.body["results"][0]["text"], "犬 が 公園 で 走る");
    let graph = post("/api/v1/graph", body).await;
    assert_eq!(graph.body["results"].as_array().unwrap().len(), 3);
}

#[tokio::test]
async fn 似ている文書がなければ検索は空でグラフはエラーになる() {
    for text in ["zzz", "。"] {
        let search = post("/api/v1/search", json!({ "text": text })).await;
        assert_eq!((search.status.as_u16(), &search.body["results"]), (200, &json!([])));
        let graph = post("/api/v1/graph", json!({ "text": text })).await;
        assert_problem(&graph, 422, "no_similar_documents");
    }
}

#[tokio::test]
async fn グラフは検索と同じ結果に座標と線を加える() {
    let body = json!({ "text": "犬が走る", "limit": 9, "seed": 1 });
    let search = post("/api/v1/search", json!({ "text": "犬が走る", "limit": 9 })).await;
    let graph = post("/api/v1/graph", body.clone()).await;
    assert_eq!(graph.status, 200);
    assert_eq!(graph.body["layout"], "KK");
    assert_eq!(graph.body["graph"], "KNN");
    assert_eq!(graph.body, post("/api/v1/graph", body).await.body, "同じ種なら同じ配置になる");

    let mut results = graph.body["results"].clone();
    for node in results.as_array_mut().unwrap() {
        let node = node.as_object_mut().unwrap();
        for (axis, size) in [("x", "width"), ("y", "height")] {
            let value = node.remove(axis).unwrap().as_f64().unwrap();
            assert!((0.0..=graph.body[size].as_f64().unwrap()).contains(&value));
        }
    }
    assert_eq!(results, search.body["results"]);

    let ids: Vec<_> = results.as_array().unwrap().iter().map(|r| r["id"].clone()).collect();
    for edge in graph.body["edges"].as_array().unwrap() {
        for end in ["source", "target"] {
            assert!(edge[end] == 0 || ids.contains(&edge[end]));
        }
        assert!((0.0..=1.0).contains(&edge["similarity"].as_f64().unwrap()));
    }
}

#[tokio::test]
async fn 画面用のapiと同じ計算結果になる() {
    let cases = [
        ("KK", "KNN", false, false, false),
        ("SE", "MST", false, false, false),
        ("MDS", "HML", false, false, false),
        ("CE", "KNN", false, false, false),
        ("KK", "MKNN", false, false, false),
        ("SE", "KNN", true, false, false),
        ("KKCE", "KNN", false, false, false),
        ("KKCE", "KNN", false, true, false),
        ("SE", "KNN", true, true, false),
        ("KK", "KNN", false, false, true),
        ("KKCE", "KNN", true, true, true),
        ("SGD", "KNN", false, true, false),
        ("TFDP", "KNN", true, true, true),
    ];
    for (layout, graph, remove, keep, extra) in cases {
        let old = post(
            "/api/graph",
            json!({
                "name": "1 a.txt", "normalText": "犬が走る", "networkType": layout,
                "graphType": graph, "searchNum": "10", "seed": 7, "removeOverlaps": remove,
                "keepAspect": keep, "stableLayout": extra, "distinctKeywords": extra,
                "blendSimilarity": extra, "weightedEdges": extra
            }),
        )
        .await;
        let new = post(
            "/api/v1/graph",
            json!({
                "text": "犬が走る", "limit": 9, "layout": layout, "graph": graph, "seed": 7,
                "removeOverlaps": remove, "keepAspect": keep, "stableLayout": extra, "distinctKeywords": extra,
                "blendSimilarity": extra, "weightedEdges": extra
            }),
        )
        .await;
        let old_points: Vec<_> =
            old.body["nodes"].as_array().unwrap().iter().map(|n| (&n["cx"], &n["cy"])).collect();
        let query = &new.body["query"];
        let new_points: Vec<_> = std::iter::once((&query["x"], &query["y"]))
            .chain(new.body["results"].as_array().unwrap().iter().map(|n| (&n["x"], &n["y"])))
            .collect();
        assert_eq!(old_points, new_points, "{layout} {graph}");
        let keywords: Vec<_> = old.body["nodes"].as_array().unwrap()[1..].iter().map(|n| &n["keyword"]).collect();
        let new_keywords: Vec<_> = new.body["results"].as_array().unwrap().iter().map(|n| &n["keyword"]).collect();
        assert_eq!(keywords, new_keywords);
        assert_eq!(
            old.body["edges"].as_array().unwrap().len(),
            new.body["edges"].as_array().unwrap().len()
        );
    }
}

/// 前半は動物、後半はスマートフォンの話。
fn two_topics() -> (String, String) {
    let animals = "犬が公園で走る。猫が公園で鳴く。馬が公園で眠る。牛が公園で食べる。鳥が公園で走る。".repeat(2);
    let phones = "smart phoneの記事。".repeat(12);
    (animals, phones)
}

#[tokio::test]
async fn 話題ごとに分けて検索できる() {
    let (animals, phones) = two_topics();
    let text = format!("{animals}{phones}");
    let search = post("/api/v1/search", json!({ "text": text, "limit": 9, "splitTopics": true })).await;
    assert_eq!(search.status, 200, "{}", search.body);
    let texts: Vec<_> = search.body["topics"].as_array().unwrap().iter().map(|t| t["text"].as_str().unwrap()).collect();
    assert_eq!(texts, [animals.as_str(), phones.as_str()]);
    assert_eq!(search.body["topics"][1]["words"].as_array().unwrap().len(), 3);
    let results = search.body["results"].as_array().unwrap();
    let topics: Vec<_> = results.iter().map(|r| r["topic"].as_u64().unwrap()).collect();
    assert_eq!(topics, [1, 2, 1, 2, 1, 2, 1, 2, 1]);
    // 動物の文書は1から20番、スマートフォンの文書は21から40番
    assert!(results.iter().all(|r| (r["id"].as_u64().unwrap() > 20) == (r["topic"] == 2)));

    // 画面用のAPIとグラフも、同じ文書を同じ順番で返す
    let ids = |list: &Value| list.as_array().unwrap().iter().map(|n| n["id"].as_u64().unwrap()).collect::<Vec<_>>();
    let graph = post("/api/v1/graph", json!({ "text": text, "limit": 9, "splitTopics": true })).await;
    assert_eq!((ids(&graph.body["results"]), &graph.body["topics"]), (ids(&search.body["results"]), &search.body["topics"]));
    let screen = json!({
        "name": "1 a.txt", "normalText": text, "networkType": "KK", "graphType": "KNN", "searchNum": "10", "splitTopics": true
    });
    let screen = post("/api/graph", screen).await;
    assert_eq!(screen.body["topics"], search.body["topics"]);
    // 画面用のAPIでは、1がクエリ文書を表す
    let own: Vec<_> = ids(&search.body["results"]).into_iter().map(|id| id + 1).collect();
    assert_eq!(ids(&screen.body["nodes"])[1..], own);
    assert!(screen.body["nodes"][0].get("topic").is_none());
    assert_eq!(screen.body["nodes"][2]["topic"], 2);

    // 話題が1つなら、分けない検索と同じ文書になる
    let split = post("/api/v1/search", json!({ "text": animals, "splitTopics": true })).await;
    let plain = post("/api/v1/search", json!({ "text": animals })).await;
    assert_eq!(split.body["topics"].as_array().unwrap().len(), 1);
    assert_eq!(ids(&split.body["results"]), ids(&plain.body["results"]));
    assert!(plain.body.get("topics").is_none() && plain.body["results"][0].get("topic").is_none());
}

#[tokio::test]
async fn 誤ったリクエストは種類の分かるエラーになる() {
    for body in [
        json!({}),
        json!({ "text": "  " }),
        json!({ "text": 1 }),
        json!({ "text": "犬", "limit": 0 }),
        json!({ "text": "犬", "limit": 1001 }),
        json!({ "text": "犬", "limit": "10" }),
        json!({ "text": "犬", "limit": -1 }),
        json!({ "text": "犬", "limti": 10 }),
    ] {
        assert_problem(&post("/api/v1/search", body.clone()).await, 422, "invalid_parameter");
        assert_problem(&post("/api/v1/graph", body).await, 422, "invalid_parameter");
    }
    let layout = post("/api/v1/graph", json!({ "text": "犬", "layout": "XX" })).await;
    assert_problem(&layout, 422, "invalid_parameter");
    assert!(layout.body["detail"].as_str().unwrap().contains("`KK`"), "使える値を示す");

    let broken = request("POST", "/api/v1/search").body(Body::from("{\"text\":")).unwrap();
    assert_problem(&send(broken).await, 400, "invalid_json");
    // Shift_JISで送られた「犬」
    let shift_jis = request("POST", "/api/v1/search")
        .body(Body::from(b"{\"text\":\"\x8c\xa2\"}".to_vec()))
        .unwrap();
    assert_problem(&send(shift_jis).await, 400, "invalid_json");

    let plain = Request::post("/api/v1/search")
        .header("host", "localhost")
        .header("content-type", "text/plain")
        .body(Body::from("{}"))
        .unwrap();
    assert_problem(&send(plain).await, 415, "unsupported_media_type");

    let large = post("/api/v1/search", json!({ "text": "a".repeat(9 * 1024 * 1024) })).await;
    assert_problem(&large, 413, "payload_too_large");
    assert_problem(&get("/api/v1/unknown").await, 404, "not_found");
    let method = get("/api/v1/search").await;
    assert_problem(&method, 405, "method_not_allowed");
    assert_eq!(method.headers["allow"], "POST");
}

#[tokio::test]
async fn 想定外のホスト名は断る() {
    let with_host = |path: &str, host: &str| {
        Request::get(path).header("host", host).body(Body::empty()).unwrap()
    };
    for host in ["localhost", "LOCALHOST:3000", "127.0.0.1:3000", "[::1]:3000", "192.168.0.5", "my-pc:80"]
    {
        assert_eq!(send(with_host("/api/v1/health", host)).await.status, 200, "{host}");
        assert_eq!(send(with_host("/", host)).await.status, 200, "{host}");
    }
    for host in ["evil.example", "localhost.evil.example", "127.0.0.1.evil.example", "my-pc2", ""] {
        assert_problem(&send(with_host("/api/v1/health", host)).await, 403, "host_not_allowed");
        assert_eq!(send(with_host("/", host)).await.status, 403, "{host}");
    }
    let none = Request::get("/api/v1/health").body(Body::empty()).unwrap();
    assert_eq!(send(none).await.status, 403);
}

#[tokio::test]
async fn 許可したサイトだけがブラウザから使える() {
    let preflight = |path: &str, origin: &str| {
        Request::options(path)
            .header("host", "localhost:3000")
            .header("origin", origin)
            .header("access-control-request-method", "POST")
            .header("access-control-request-headers", "content-type")
            .body(Body::empty())
            .unwrap()
    };
    let allowed = send(preflight("/api/v1/search", "https://app.example")).await;
    assert_eq!(allowed.status, 200);
    assert_eq!(allowed.headers["access-control-allow-origin"], "https://app.example");
    assert_eq!(allowed.headers["access-control-allow-headers"], "content-type");

    for (path, origin) in [
        ("/api/v1/search", "https://evil.example"),
        ("/api/v1/search", "null"),
        ("/api/graph", "https://app.example"),
    ] {
        let reply = send(preflight(path, origin)).await;
        assert!(!reply.headers.contains_key("access-control-allow-origin"), "{path} {origin}");
    }

    // エラーの応答も、許可したサイトからは読み取れる
    let error = request("POST", "/api/v1/search")
        .header("origin", "https://app.example")
        .body(Body::from("{}"))
        .unwrap();
    let error = send(error).await;
    assert_problem(&error, 422, "invalid_parameter");
    assert_eq!(error.headers["access-control-allow-origin"], "https://app.example");
}

/// 値が、仕様書のスキーマに書かれた項目だけでできていることを確かめる。
fn assert_matches(document: &Value, schema: &Value, value: &Value, path: &str) {
    if let Some(reference) = schema["$ref"].as_str() {
        let target = document.pointer(reference.trim_start_matches('#')).expect(reference);
        return assert_matches(document, target, value, path);
    }
    if let Some(parts) = schema["allOf"].as_array() {
        // flattenした型。項目を1つの型にまとめてから比べる
        let mut merged = json!({ "type": "object", "properties": {}, "required": [] });
        for part in parts {
            let part = match part["$ref"].as_str() {
                Some(r) => document.pointer(r.trim_start_matches('#')).unwrap(),
                None => part,
            };
            for (key, property) in part["properties"].as_object().unwrap() {
                merged["properties"][key] = property.clone();
            }
            let required = part["required"].as_array().unwrap().clone();
            merged["required"].as_array_mut().unwrap().extend(required);
        }
        return assert_matches(document, &merged, value, path);
    }
    if let Some(values) = schema["enum"].as_array() {
        return assert!(values.contains(value), "{path}: {value}");
    }
    if let Some(options) = schema["oneOf"].as_array() {
        // 列挙型で、値ごとに説明を付けた形
        let found = options.iter().any(|o| {
            o["const"] == *value || o["enum"].as_array().is_some_and(|e| e.contains(value))
        });
        return assert!(found, "{path}: {value}");
    }
    let kinds = match &schema["type"] {
        Value::Array(kinds) => kinds.clone(),
        kind => vec![kind.clone()],
    };
    let matches = |kind: &Value| match kind.as_str().expect(path) {
        "object" => value.is_object(),
        "array" => value.is_array(),
        "string" => value.is_string(),
        "integer" => value.is_u64(),
        "number" => value.is_number(),
        "boolean" => value.is_boolean(),
        "null" => value.is_null(),
        kind => panic!("{path}: {kind}"),
    };
    assert!(kinds.iter().any(matches), "{path}: {value} / {schema}");
    if let Value::Array(items) = value {
        for item in items {
            assert_matches(document, &schema["items"], item, &format!("{path}[]"));
        }
    }
    if let Value::Object(fields) = value {
        for (key, field) in fields {
            let property = &schema["properties"][key];
            assert!(!property.is_null(), "{path}.{key}が仕様書にない");
            assert_matches(document, property, field, &format!("{path}.{key}"));
        }
        for key in schema["required"].as_array().unwrap() {
            assert!(fields.contains_key(key.as_str().unwrap()), "{path}.{key}が応答にない");
        }
    }
}

#[tokio::test]
async fn 仕様書と実際の応答が一致する() {
    let document = get("/api/v1/openapi.json").await;
    assert_eq!(document.status, 200);
    let document = document.body;
    assert!(document["openapi"].as_str().unwrap().starts_with("3.1"));

    let response = |method: &str, path: &str, status: &str, kind: &str| {
        document["paths"][path][method]["responses"][status]["content"][kind]["schema"].clone()
    };
    let json_type = "application/json";
    let health = get("/api/v1/health").await;
    assert_matches(&document, &response("get", "/api/v1/health", "200", json_type), &health.body, "health");
    for (path, actual) in [
        ("/api/v1/collections", "/api/v1/collections"),
        ("/api/v1/collections/{name}", "/api/v1/collections/default"),
    ] {
        let reply = get(actual).await;
        assert_eq!(reply.status, 200);
        assert_matches(&document, &response("get", path, "200", json_type), &reply.body, path);
    }
    assert_eq!(document["components"]["securitySchemes"]["writeToken"]["scheme"], "bearer");
    for method in ["put", "delete"] {
        let security = &document["paths"]["/api/v1/collections/{name}"][method]["security"];
        assert_eq!(*security, json!([{}, { "writeToken": [] }]), "{method}");
    }
    for path in ["/api/v1/search", "/api/v1/graph"] {
        for split in [false, true] {
            let body = json!({ "text": "犬が走る", "includeText": true, "splitTopics": split });
            let reply = post(path, body).await;
            assert_matches(&document, &response("post", path, "200", json_type), &reply.body, path);
        }
        let error = post(path, json!({})).await;
        let schema = response("post", path, "4XX", "application/problem+json");
        assert_matches(&document, &schema, &error.body, "problem");

        let name = if path.ends_with("search") { "SearchRequest" } else { "GraphRequest" };
        assert_eq!(document["components"]["schemas"][name]["required"], json!(["text"]), "{name}");
    }
}

#[tokio::test]
async fn 順位の計算方法と単語の重みを選べる() {
    for path in ["/api/v1/search", "/api/v1/graph"] {
        let default = post(path, json!({ "text": "犬が公園で走る" })).await;
        let explicit = post(path, json!({ "text": "犬が公園で走る", "ranking": "TFIDF", "weights": {} })).await;
        assert_eq!(default.body["results"][0]["similarity"], explicit.body["results"][0]["similarity"]);

        let reply = post(path, json!({ "text": "犬が公園で走る", "ranking": "BM25" })).await;
        assert_eq!(reply.status, 200, "{}", reply.body);
        assert_eq!(reply.body["results"][0]["name"], "文書 0.txt");
        let similarity = reply.body["results"][0]["similarity"].as_f64().unwrap();
        assert!(similarity > 0.0 && similarity <= 1.0);
        assert_ne!(reply.body["results"][0]["similarity"], default.body["results"][0]["similarity"]);

        let weights = json!({ "犬": 0, "公園": 0, "文章にない単語": 5 });
        let reply = post(path, json!({ "text": "犬が公園で走る", "weights": weights })).await;
        assert_eq!(reply.body["results"][0]["keyword"], "走る", "{}", reply.body);

        for wrong in [
            json!({ "text": "犬", "ranking": "bm25" }),
            json!({ "text": "犬", "ranking": "HYBRID" }),
            json!({ "text": "犬", "weights": { "犬": -1 } }),
            json!({ "text": "犬", "weights": { "犬": 11 } }),
            json!({ "text": "犬", "weights": { "犬": "重視" } }),
        ] {
            assert_problem(&post(path, wrong).await, 422, "invalid_parameter");
        }
    }
}
