//! グラフ生成のAPIの振る舞いを、小さなデータで確かめる。

use documents_network::dataset::Dataset;
use documents_network::search::Index;
use documents_network::server::{App, GraphRequest, GraphResponse};
use documents_network::tokenizer::Tokenizer;

fn app() -> App {
    let animals = ["犬", "猫", "馬", "牛", "鳥"];
    let verbs = ["走る", "鳴く", "眠る", "食べる"];
    let texts: Vec<String> = animals
        .iter()
        .flat_map(|a| verbs.iter().map(move |v| format!("{a} が 公園 で {v}")))
        .chain((0..20).map(|i| format!("smart phone の 記事 {i}")))
        .collect();
    App {
        dataset: Dataset {
            names: (0..texts.len()).map(|i| format!("文書 {i}.txt")).collect(),
            index: Index::new(texts.iter().map(String::as_str)),
            texts,
            generated: false,
        },
        tokenizer: Tokenizer::new().unwrap(),
        seed: None,
    }
}

fn request(text: &str) -> GraphRequest {
    GraphRequest {
        name: "1 my query.csv".to_owned(),
        normal_text: text.to_owned(),
        wakachi_text: None,
        network_type: "KK".to_owned(),
        graph_type: "KNN".to_owned(),
        search_num: "10".to_owned(),
        seed: Some(1),
    }
}

fn positions(response: &GraphResponse) -> Vec<(usize, f64, f64)> {
    response.nodes.iter().map(|n| (n.id, n.cx, n.cy)).collect()
}

#[test]
fn 空白と改行を含むクエリでもノードの情報が崩れない() {
    let response = app().generate(request("a smart phone\n")).unwrap();
    assert_eq!(response.nodes[0].file_name, "my query.csv");
    assert_eq!(response.nodes[0].title, "a smart phone\n");
    assert_eq!((response.nodes[0].id, response.nodes[0].r), (1, 12));
    assert!(response.nodes[1].file_name.starts_with("文書 "));
    assert!(response.nodes[1].title.starts_with("smart phone"));
}

#[test]
fn 順位と類似度と貢献の大きい単語を返す() {
    let response = app().generate(request("犬が公園で走る")).unwrap();
    for (i, node) in response.nodes.iter().enumerate() {
        assert_eq!(node.rank, i);
        assert_eq!(node.contributions[0].word, node.keyword);
        assert!((1..=5).contains(&node.contributions.len()));
        assert!(node.contributions.iter().map(|c| c.share).sum::<f64>() <= 1.000001);
    }
    assert!(response.nodes.is_sorted_by(|a, b| a.query_similarity >= b.query_similarity));
    assert!((response.nodes[0].query_similarity - 1.0).abs() < 1e-9);
}

#[test]
fn すべての手法で座標が描画領域に収まる() {
    let app = app();
    for network_type in ["SE", "MDS", "CE", "KK"] {
        for graph_type in ["KNN", "MST", "HML"] {
            for search_num in ["2", "3", "10"] {
                let response = app
                    .generate(GraphRequest {
                        network_type: network_type.to_owned(),
                        graph_type: graph_type.to_owned(),
                        search_num: search_num.to_owned(),
                        ..request("犬が公園で走る")
                    })
                    .unwrap();
                assert_eq!(response.nodes.len().to_string(), search_num);
                assert!(!response.edges.is_empty());
                for node in &response.nodes {
                    assert!((0.0..=1600.0).contains(&node.cx), "{network_type} {graph_type}");
                    assert!((0.0..=700.0).contains(&node.cy), "{network_type} {graph_type}");
                }
                for edge in &response.edges {
                    assert!((0.0..=1.000001).contains(&edge.similarity));
                }
            }
        }
    }
}

#[test]
fn 同時に実行しても単独実行と同じ結果になる() {
    let app = app();
    let queries = ["犬が走る", "猫が鳴く", "smart phone", "鳥が眠る"];
    let expected: Vec<_> =
        queries.iter().map(|q| positions(&app.generate(request(q)).unwrap())).collect();
    std::thread::scope(|scope| {
        for _ in 0..8 {
            for (query, expected) in queries.iter().zip(&expected) {
                let app = &app;
                scope.spawn(move || {
                    assert_eq!(&positions(&app.generate(request(query)).unwrap()), expected);
                });
            }
        }
    });
}

#[test]
fn 返された種を指定すると配置を再現できる() {
    let app = app();
    let first = app.generate(GraphRequest { seed: None, ..request("犬が走る") }).unwrap();
    let again =
        app.generate(GraphRequest { seed: Some(first.seed), ..request("犬が走る") }).unwrap();
    assert_eq!(positions(&first), positions(&again));
}

#[test]
fn 不正な入力はエラーになる() {
    let app = app();
    let invalid = [
        GraphRequest { network_type: "XX".to_owned(), ..request("犬") },
        GraphRequest { graph_type: "XX".to_owned(), ..request("犬") },
        GraphRequest { search_num: "0".to_owned(), ..request("犬") },
        request("。"),
        request("zzz"),
    ];
    for request in invalid {
        assert!(app.generate(request).is_err());
    }
}
