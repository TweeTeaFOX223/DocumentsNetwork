//! グラフ生成のAPIの振る舞いを、小さなデータで確かめる。

mod common;

use common::app;
use documents_network::server::{GraphRequest, GraphResponse};

fn request(text: &str) -> GraphRequest {
    GraphRequest {
        name: "1 my query.csv".to_owned(),
        normal_text: text.to_owned(),
        wakachi_text: None,
        network_type: "KK".to_owned(),
        graph_type: "KNN".to_owned(),
        search_num: "10".to_owned(),
        seed: Some(1),
        remove_overlaps: false,
        keep_aspect: false,
        stable_layout: false,
        distinct_keywords: false,
        collection: None,
        ranking: None,
        weights: Default::default(),
        exclude_document: None,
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
    for network_type in ["SE", "MDS", "CE", "KK", "KKCE"] {
        for graph_type in ["KNN", "MST", "HML", "MKNN"] {
            for (search_num, remove_overlaps, keep_aspect) in [
                ("2", false, false),
                ("3", false, false),
                ("10", false, false),
                ("3", true, false),
                ("10", true, false),
                ("2", false, true),
                ("10", false, true),
                ("10", true, true),
            ] {
                let response = app
                    .generate(GraphRequest {
                        network_type: network_type.to_owned(),
                        graph_type: graph_type.to_owned(),
                        search_num: search_num.to_owned(),
                        remove_overlaps,
                        keep_aspect,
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

#[test]
fn 順位の計算方法と単語の重みと除く文書を指定できる() {
    let app = app();
    let run = |ranking: &str, weights: &[(&str, f64)], exclude_document| {
        app.generate(GraphRequest {
            ranking: Some(ranking.to_owned()),
            weights: weights.iter().map(|&(word, weight)| (word.to_owned(), weight)).collect(),
            exclude_document,
            ..request("犬が公園で走る")
        })
    };
    for ranking in ["TFIDF", "BM25"] {
        let response = run(ranking, &[], None).unwrap();
        assert_eq!(response.nodes[1].file_name, "文書 0.txt", "{ranking}");
        assert!(response.nodes.iter().all(|n| (0.0..=1.000001).contains(&n.query_similarity)));
        let words: Vec<&str> = response.query_words.iter().map(|c| c.word.as_str()).collect();
        assert!(words.contains(&"犬") && words.contains(&"走る"), "{words:?}");

        // 自分自身を除く。1は「文書 0.txt」
        let response = run(ranking, &[], Some(1)).unwrap();
        assert!(response.nodes.iter().all(|n| n.file_name != "文書 0.txt"), "{ranking}");

        let response = run(ranking, &[("犬", 0.0), ("公園", 0.0)], None).unwrap();
        assert!(response.nodes[1..].iter().all(|n| n.contributions.iter().all(|c| c.word != "犬" && c.word != "公園")));
    }
    for (ranking, weights, exclude, expected) in [
        ("XX", vec![], None, "ranking"),
        ("HYBRID", vec![], None, "--embedding"),
        ("BM25", vec![("犬", -1.0)], None, "weights"),
        ("BM25", vec![("犬", f64::NAN)], None, "weights"),
        ("BM25", vec![], Some(0), "excludeDocument"),
    ] {
        let error = run(ranking, &weights, exclude).err().unwrap().0;
        assert!(error.contains(expected), "{error}");
    }
}

#[test]
fn 形を安定させると種を指定しなくても同じ図になる() {
    let app = app();
    let generate = |stable_layout| {
        let request = GraphRequest { seed: None, stable_layout, ..request("犬が公園で走る") };
        app.generate(request).unwrap()
    };
    let (first, second) = (generate(true), generate(true));
    assert_eq!((first.seed, second.seed), (1, 1));
    assert_eq!(positions(&first), positions(&second));
    let ids = |response: &GraphResponse| response.nodes.iter().map(|n| (n.id, n.keyword.clone())).collect::<Vec<_>>();
    assert_eq!(ids(&first), ids(&generate(false)), "順位と説明語は変えない");
}
