//! 「追加の検討」タブの、多数のクエリによる検証を、付属のデータで確かめる。

use std::path::Path;
use std::sync::Arc;

use axum::body::{to_bytes, Body};
use axum::http::Request;
use documents_network::dataset::Dataset;
use documents_network::server::{router, Access, App};
use documents_network::tokenizer::Tokenizer;
use serde_json::{json, Value};
use tower::ServiceExt;

fn app() -> Arc<App> {
    let tokenizer = Tokenizer::new().unwrap();
    let dataset = Dataset::load(Path::new("../0_data"), &tokenizer).unwrap();
    Arc::new(App::new(dataset, tokenizer, Some(1)))
}

async fn post(app: &Arc<App>, path: &str, body: Value) -> (u16, Value) {
    let request = Request::post(path)
        .header("host", "localhost:3000")
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let response = router(app.clone(), Access::default()).oneshot(request).await.unwrap();
    let status = response.status().as_u16();
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

/// 名前に`name`を含む指標の、方法ごとの平均。測れない方法は`None`。
fn means(reply: &Value, name: &str, judge: Value) -> Vec<Option<f64>> {
    let metrics = reply["metrics"].as_array().unwrap();
    let metric = metrics.iter().position(|m| m["name"].as_str().unwrap().contains(name) && m["judge"] == judge).unwrap();
    let queries = reply["values"].as_array().unwrap();
    (0..reply["rows"].as_array().unwrap().len())
        .map(|row| {
            let values: Vec<f64> = queries.iter().filter_map(|query| query[row][metric].as_f64()).collect();
            (!values.is_empty()).then(|| values.iter().sum::<f64>() / values.len() as f64)
        })
        .collect()
}

#[tokio::test]
async fn 多数のクエリで方法を比べる() {
    let app = app();
    let run = |body: Value| {
        let app = app.clone();
        async move {
            let (status, reply) = post(&app, "/api/trial", body).await;
            assert_eq!(status, 200, "{reply}");
            assert!(!reply["values"].as_array().unwrap().is_empty());
            for query in reply["values"].as_array().unwrap() {
                assert_eq!(query.as_array().unwrap().len(), reply["rows"].as_array().unwrap().len());
                for row in query.as_array().unwrap() {
                    assert_eq!(row.as_array().unwrap().len(), reply["metrics"].as_array().unwrap().len());
                }
            }
            reply
        }
    };
    let all = |values: Vec<Option<f64>>| -> Vec<f64> { values.into_iter().map(Option::unwrap).collect() };

    // 話題ごとの検索は、一覧より、最も少ない話題の関連文書を多く見つける
    let reading = run(json!({ "kind": "reading", "count": 12, "topics": 2 })).await;
    for judge in ["auto", "category"] {
        let least = all(means(&reading, "最も少ない", json!(judge)));
        assert!(least[9] > least[0], "{judge} {least:?}");
        assert!(least[9] > least[1] && least[9] > least[4], "{judge} {least:?}");
    }
    // 話題が1つのときは、話題を前提にする方法を使わない
    let single = run(json!({ "kind": "reading", "count": 6, "topics": 1 })).await;
    let found = means(&single, "合計", json!("auto"));
    assert_eq!(found.iter().map(Option::is_some).collect::<Vec<_>>(), [true, true, true, true, true, true, true, false, true, true, false]);
    // 正解に使う文を伏せているため、一覧も満点にはならない
    assert!(found[0].unwrap() < 10.0);

    let split = run(json!({ "kind": "split", "count": 20 })).await;
    assert!(all(means(&split, "区切りの一致率（話題2〜3個）", Value::Null)).iter().all(|&v| v > 0.8));

    // 話題分割は、隣の文だけを比べる先行研究の分け方より正確
    let methods = run(json!({ "kind": "methods", "count": 40 })).await;
    for length in ["3文まで：区切りの一致率", "60文まで：区切りの一致率"] {
        let agreement = all(means(&methods, length, Value::Null));
        assert!(agreement[2..].iter().all(|&v| v < agreement[0]), "{length} {agreement:?}");
    }

    // 論文の4つの方法では、cvはばねモデル法、近傍の保存率はクロスエントロピー法が最も良い
    let layout = run(json!({ "kind": "layout", "count": 8 })).await;
    let cv = all(means(&layout, "cv", Value::Null));
    assert!(cv[3] < cv[0] && cv[3] < cv[1] && cv[3] < cv[2]);
    let preserved = all(means(&layout, "近傍の保存率", Value::Null));
    assert!(preserved[2] > preserved[3] && preserved[6] > preserved[3] && preserved[8] > preserved[6]);
    let short = all(means(&layout, "似ているほど", Value::Null));
    assert!(short[9] > 0.7 && short[3] < 0.4);

    // 位置を入れ替えるほど紛らわしい文書は増えるが、cvは小さくなる
    let damage = run(json!({ "kind": "damage", "count": 8 })).await;
    let intruders = all(means(&damage, "紛らわしい", Value::Null));
    assert!(intruders.windows(2).all(|pair| pair[0] < pair[1]), "{intruders:?}");
    let cv = all(means(&damage, "cv", Value::Null));
    // 10%と25%の差は小さく、クエリが少ないと逆になることがある
    assert!(cv[1].min(cv[2]) > cv[3] && cv[3] > cv[4], "{cv:?}");
    assert_eq!(all(means(&damage, "近傍の保存率", Value::Null))[0], {
        let layout = run(json!({ "kind": "layout", "count": 8 })).await;
        all(means(&layout, "近傍の保存率", Value::Null))[3]
    });

    let stability = run(json!({ "kind": "stability", "count": 4 })).await;
    let same = means(&stability, "同じ割合", Value::Null);
    assert!(same[4] > same[0] && same[5].is_none());
    let moved = all(means(&stability, "1割減らした", Value::Null));
    assert!(moved[5] < moved[4] && moved[4] < moved[0]);

    let links = run(json!({ "kind": "links", "count": 20 })).await;
    let keyword = all(means(&links, "同じ説明語", Value::Null));
    let category = all(means(&links, "同じ分類", Value::Null));
    assert!(keyword[0] > keyword[2] && keyword[2] > keyword[3]);
    assert!(category[2] > category[0] && category[0] > category[3]);

    let keywords = run(json!({ "kind": "keywords", "count": 4, "ranking": "BM25" })).await;
    let removed = all(means(&keywords, "除くと", Value::Null));
    assert!(removed[0] > removed[2]);

    let search = run(json!({ "kind": "search", "count": 100 })).await;
    let first = all(means(&search, "1位に入る", Value::Null));
    assert_eq!(first.len(), 2);
    assert!(first.iter().all(|&v| v > 0.4 && v < 0.9), "{first:?}");

    let concentration = run(json!({ "kind": "concentration", "count": 20 })).await;
    let words = all(means(&concentration, "0.5に達する", Value::Null));
    assert!(words[0] < 20.0 && words[1] > 100.0);

    // 少しずつ計算しても、まとめて計算しても同じ値になる
    for kind in ["damage", "keywords", "split", "methods"] {
        let whole = run(json!({ "kind": kind, "count": 4, "seed": 5 })).await;
        let mut parts = Vec::new();
        for offset in [0, 2] {
            let part = run(json!({ "kind": kind, "count": 2, "offset": offset, "seed": 5 })).await;
            assert_eq!(part["hasMore"], true);
            parts.extend(part["values"].as_array().unwrap().clone());
        }
        assert_eq!(whole["values"], Value::Array(parts), "{kind}");
    }
    let end = post(&app, "/api/trial", json!({ "kind": "links", "count": 10, "offset": 7363 })).await.1;
    assert_eq!((end["hasMore"].clone(), end["values"].as_array().unwrap().len()), (json!(false), 5));
}

#[tokio::test]
async fn 共起ネットワークを作って描ける() {
    let app = app();
    let (status, words) = post(&app, "/api/study/words", json!({ "seed": 1 })).await;
    assert_eq!(status, 200);
    let edges = words["edges"].as_str().unwrap();
    assert_eq!(edges.lines().count(), 240);
    assert_eq!(post(&app, "/api/study/words", json!({ "seed": 1 })).await.1, words);
    assert_ne!(post(&app, "/api/study/words", json!({ "seed": 2 })).await.1, words);
    let (status, reply) = post(&app, "/api/study", json!({ "edges": edges, "layout": "TFDP" })).await;
    assert_eq!(status, 200);
    let nodes = reply["nodes"].as_array().unwrap();
    assert!((60..=120).contains(&(nodes.len() + reply["dropped"].as_u64().unwrap() as usize)));
}

#[tokio::test]
async fn 誤った条件は理由を返す() {
    let app = app();
    for (body, reason) in [
        (json!({ "kind": "layout", "count": 0 }), "count"),
        (json!({ "kind": "layout", "count": 501 }), "count"),
        (json!({ "kind": "reading", "count": 1, "topics": 4 }), "topics"),
        (json!({ "kind": "keywords", "count": 1, "ranking": "HYBRID" }), "HYBRID"),
        (json!({ "kind": "layout", "count": 1, "collection": "none" }), "見つかりません"),
    ] {
        let (status, reply) = post(&app, "/api/trial", body).await;
        assert_eq!(status, 400);
        assert!(reply["error"].as_str().unwrap().contains(reason), "{reply}");
    }
    assert_eq!(post(&app, "/api/trial", json!({ "kind": "none", "count": 1 })).await.0, 422);
}
