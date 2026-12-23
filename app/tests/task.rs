//! 「人による比較」タブの問題作りを、付属のデータで確かめる。

mod common;

use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;

use axum::body::{to_bytes, Body};
use axum::http::Request;
use documents_network::dataset::Dataset;
use documents_network::server::{router, Access, App};
use documents_network::tokenizer::Tokenizer;
use serde_json::{json, Value};
use tower::ServiceExt;

async fn post(app: &Arc<App>, body: Value) -> (u16, Value) {
    let request = Request::post("/api/task")
        .header("host", "localhost:3000")
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let response = router(app.clone(), Access::default()).oneshot(request).await.unwrap();
    let status = response.status().as_u16();
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

fn list(value: &Value) -> &Vec<Value> {
    value.as_array().unwrap()
}

fn numbers(value: &Value) -> Vec<usize> {
    list(value).iter().map(|v| v.as_u64().unwrap() as usize).collect()
}

fn queries(reply: &Value) -> Vec<u64> {
    list(&reply["questions"]).iter().map(|q| q["nodes"][0]["document"].as_u64().unwrap()).collect()
}

#[tokio::test]
async fn 同じ種なら同じ問題になり正解が定義と合う() {
    let tokenizer = Tokenizer::new().unwrap();
    let dataset = Dataset::load(Path::new("../0_data"), &tokenizer).unwrap();
    let names = dataset.names.clone();
    // 付属のデータの分類は、ファイル名の番号より前の部分で決まる
    let group = |node: &Value| {
        let name = &names[node["document"].as_u64().unwrap() as usize - 1];
        name[..name.rfind('-').unwrap()].to_owned()
    };
    let app = Arc::new(App::new(dataset, tokenizer, Some(1)));
    let ask = |kind: &str, offset: usize, count: usize| {
        let body = json!({ "kind": kind, "seed": 7, "offset": offset, "count": count, "documents": 100 });
        let app = app.clone();
        async move {
            let (status, reply) = post(&app, body).await;
            assert_eq!(status, 200, "{reply}");
            assert_eq!(list(&reply["questions"]).len(), count);
            reply
        }
    };

    let topic = ask("topic", 0, 4).await;
    let reason = ask("reason", 0, 4).await;
    for question in list(&topic["questions"]).iter().chain(list(&reason["questions"])) {
        let nodes = list(&question["nodes"]);
        assert_eq!(nodes.len(), 100);
        // クエリ文書自身は検索結果に出さない
        assert!(nodes[1..].iter().all(|node| node["document"] != nodes[0]["document"]));
        for (i, node) in nodes.iter().enumerate() {
            let similar = numbers(&node["similar"]);
            assert_eq!(similar.len(), 10);
            assert!(similar.iter().all(|&k| k != 0 && k != i && k < nodes.len()));
        }
        assert!(list(&question["edges"]).iter().all(|edge| numbers(edge).iter().all(|&k| k < nodes.len())));
        // 凡例の順番から、件数の多い説明語が分からないようにする
        let legend: Vec<&str> = list(&question["legend"]).iter().map(|v| v.as_str().unwrap()).collect();
        assert!(legend.is_sorted() && legend.len() <= 7);
    }
    for question in list(&topic["questions"]) {
        let nodes = list(&question["nodes"]);
        let sample = question["sample"].as_u64().unwrap() as usize;
        let expected: Vec<usize> =
            (1..nodes.len()).filter(|&i| i != sample && group(&nodes[i]) == group(&nodes[sample])).collect();
        assert_eq!(numbers(&question["answers"]), expected);
        assert!((5..=39).contains(&expected.len()), "{}", expected.len());
    }
    let mut positions = HashSet::new();
    for question in list(&reason["questions"]) {
        let nodes = list(&question["nodes"]);
        let counts: Vec<usize> = list(&question["choices"])
            .iter()
            .map(|word| nodes[1..].iter().filter(|node| node["keyword"] == *word).count())
            .collect();
        assert_eq!(counts.len(), 4);
        let answer = numbers(&question["answers"])[0];
        positions.insert(answer);
        let second = counts.iter().enumerate().filter(|&(i, _)| i != answer).map(|(_, &count)| count).max().unwrap();
        assert!(counts[answer] as f64 >= 1.3 * second as f64, "{counts:?}");
        assert!(list(&question["choices"]).iter().all(|word| list(&question["legend"]).contains(word)));
    }
    assert!(positions.len() > 1, "正解の選択肢の位置が、いつも同じになっている");

    // 途中から作っても、まとめて作った場合と同じ問題になる。2種類の問題で、同じ文章は使わない
    assert_eq!(ask("topic", 2, 2).await["questions"], json!(list(&topic["questions"])[2..]));
    let all: HashSet<u64> = queries(&topic).into_iter().chain(queries(&reason)).collect();
    assert_eq!(all.len(), 8);

    for (key, value) in [("count", 0), ("count", 31), ("offset", 101), ("documents", 29), ("documents", 201)] {
        let mut body = json!({ "kind": "topic", "seed": 1, "count": 1, "documents": 100 });
        body[key] = json!(value);
        assert_eq!(post(&app, body).await.0, 400, "{key} {value}");
    }
}

#[tokio::test]
async fn 分類がないデータでは理由を説明する() {
    let app = Arc::new(common::app());
    let (status, reply) = post(&app, json!({ "kind": "topic", "seed": 1, "count": 1, "documents": 30 })).await;
    assert_eq!(status, 400);
    assert!(reply["error"].as_str().unwrap().contains("分類がない"), "{reply}");
    let (status, reply) = post(&app, json!({ "kind": "reason", "seed": 1, "count": 1, "documents": 30 })).await;
    assert_eq!(status, 400);
    assert!(reply["error"].as_str().unwrap().contains("足りない"), "{reply}");
}
