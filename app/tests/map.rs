//! コーパス全体の地図(おまけの機能)の画面用API。

mod common;

use std::sync::Arc;

use axum::body::{to_bytes, Body};
use axum::http::{Request, StatusCode};
use documents_network::dataset::Dataset;
use documents_network::overview::MAX_DOCUMENTS;
use documents_network::search::Index;
use documents_network::server::{router, Access, App};
use documents_network::tokenizer::Tokenizer;
use serde_json::Value;
use tower::ServiceExt;

async fn get_from(host: &str, path: &str) -> (StatusCode, Value) {
    let request = Request::builder().uri(path).header("host", host).body(Body::empty()).unwrap();
    let response =
        router(Arc::new(common::app()), Access::default()).oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

async fn get(path: &str) -> (StatusCode, Value) {
    get_from("localhost:3000", path).await
}

fn numbers(value: &Value) -> Vec<f64> {
    value.as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).collect()
}

#[tokio::test]
async fn 地図は全文書の座標と全体をつなぐ線を返す() {
    for layout in ["PMDS", "SGD", "TFDP"] {
        let (status, body) = get(&format!("/api/map?layout={layout}")).await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["layout"], layout);
        let (x, y) = (numbers(&body["x"]), numbers(&body["y"]));
        let (width, height) = (body["width"].as_f64().unwrap(), body["height"].as_f64().unwrap());
        assert_eq!(x.len(), 40);
        assert_eq!(y.len(), 40);
        assert!(x.iter().all(|&v| (0.0..=width).contains(&v)));
        assert!(y.iter().all(|&v| (0.0..=height).contains(&v)));
        assert_eq!(body["names"].as_array().unwrap().len(), 40);

        // 線をたどると、すべての文書に届く
        let edges: Vec<usize> =
            body["edges"].as_array().unwrap().iter().map(|v| v.as_u64().unwrap() as usize).collect();
        assert_eq!(edges.len() % 2, 0);
        assert_eq!(edges.len() / 2, body["graph"]["edges"].as_u64().unwrap() as usize);
        let mut graph = vec![Vec::new(); 40];
        for pair in edges.chunks(2) {
            graph[pair[0]].push(pair[1]);
            graph[pair[1]].push(pair[0]);
        }
        let mut seen = vec![false; 40];
        let mut stack = vec![0];
        seen[0] = true;
        while let Some(i) = stack.pop() {
            for &j in &graph[i] {
                if !seen[j] {
                    seen[j] = true;
                    stack.push(j);
                }
            }
        }
        assert!(seen.iter().all(|&s| s), "{layout}");

        // テスト用の文書名(「文書 0.txt」など)は分類の形式に合わないため、色分けしない
        assert_eq!(body["groupNames"], serde_json::json!(["すべての文書"]));
        assert!(body["groups"].as_array().unwrap().iter().all(|g| g == 0));
        // 自動で分けた話題は、全文書に付く
        let topics = body["topics"].as_array().unwrap();
        let topic_names = body["topicNames"].as_array().unwrap();
        assert_eq!(topics.len(), 40);
        assert!(topics.iter().all(|t| (t.as_u64().unwrap() as usize) < topic_names.len()), "{body}");
        for name in ["stress", "neighborhood", "overlap"] {
            let value = body["metrics"][name].as_f64().unwrap();
            assert!((0.0..=1.0).contains(&value), "{layout} {name} {value}");
        }
    }
}

#[tokio::test]
async fn 地図は起動し直しても同じ配置になる() {
    for layout in ["PMDS", "SGD", "TFDP"] {
        let path = format!("/api/map?layout={layout}");
        let (first, second) = (get(&path).await.1, get(&path).await.1);
        assert_eq!(first["x"], second["x"], "{layout}");
        assert_eq!(first["y"], second["y"], "{layout}");
    }
}

#[tokio::test]
async fn 配置方法の既定はt_fdpで誤った名前は断る() {
    assert_eq!(get("/api/map").await.1["layout"], "TFDP");
    let (status, body) = get("/api/map?layout=KK").await;
    assert_eq!(status, 400);
    assert!(body["error"].as_str().unwrap().contains("PMDS"));
}

#[tokio::test]
async fn 地図で選んだ文書の本文を返す() {
    let (status, body) = get("/api/map/documents/1").await;
    assert_eq!(status, 200);
    assert_eq!(body["id"], 1);
    assert_eq!(body["name"], "文書 0.txt");
    assert_eq!(body["text"], "犬 が 公園 で 走る");
    for id in ["0", "41", "x"] {
        let (status, _) = get(&format!("/api/map/documents/{id}")).await;
        assert!(status == 404 || status == 400, "{id} {status}");
    }
}

#[tokio::test]
async fn 文書が多すぎれば計算せずに断る() {
    let texts = vec!["犬".to_owned(); MAX_DOCUMENTS + 1];
    let dataset = Dataset {
        names: texts.clone(),
        index: Index::new(texts.iter().map(String::as_str)),
        texts,
        categories: None,
        generated: false,
        report: Default::default(),
    };
    let app = App::new(dataset, Tokenizer::new().unwrap(), None);
    let request =
        Request::builder().uri("/api/map?layout=PMDS").header("host", "localhost").body(Body::empty()).unwrap();
    let response = router(Arc::new(app), Access::default()).oneshot(request).await.unwrap();
    assert_eq!(response.status(), 422);
    let body: Value = serde_json::from_slice(&to_bytes(response.into_body(), usize::MAX).await.unwrap()).unwrap();
    assert!(body["error"].as_str().unwrap().contains("50,001件"), "{body}");
}

#[tokio::test]
async fn 地図の画面を返す() {
    for path in ["/map.html", "/css/map.css", "/js/map.js"] {
        assert_eq!(get(path).await.0, 200, "{path}");
    }
}

#[tokio::test]
async fn 地図も想定外のホスト名は断る() {
    let (status, _) = get_from("evil.example", "/api/map").await;
    assert_eq!(status, 403);
    let (status, _) = get_from("evil.example", "/map.html").await;
    assert_eq!(status, 403);
}
