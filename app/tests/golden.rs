//! C版の出力(tests/golden)と一致することを確かめる。
//!
//! 正解データの作り方はtests/golden/generate.cに書いてある。

use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use documents_network::graph::{self, Graph, GraphType};
use documents_network::layout::{self, Fit, LayoutType};
use documents_network::search::{Index, SearchResult};

const GRAPHS: [(&str, &str, GraphType); 3] = [
    ("knn", "KNN", GraphType::Knn),
    ("mst", "MST", GraphType::Mst),
    ("hml", "HML", GraphType::Hml),
];
// SEはC版に誤りがあるため比較しない(se.cの計算はc-compatibleブランチに残している)
const LAYOUTS: [(&str, LayoutType); 3] = [
    ("MDS", LayoutType::Mds),
    ("CE", LayoutType::Ce),
    ("KK", LayoutType::Kk),
];

static INDEX: LazyLock<Index> = LazyLock::new(|| {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../0_data/wakachi.txt");
    let text = std::fs::read_to_string(path).unwrap();
    Index::new(text.lines())
});

/// 正解データのディレクトリと検索文書数。ディレクトリ名の末尾が検索文書数を表す。
fn cases() -> Vec<(PathBuf, usize)> {
    let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden");
    let cases: Vec<_> = std::fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.is_dir())
        .map(|path| {
            let name = path.file_name().unwrap().to_str().unwrap();
            let limit = name.rsplit_once("_k").unwrap().1.parse().unwrap();
            (path, limit)
        })
        .collect();
    assert_eq!(cases.len(), 5);
    cases
}

fn read(directory: &Path, name: &str) -> String {
    std::fs::read_to_string(directory.join(name)).unwrap()
}

fn search(directory: &Path, limit: usize) -> SearchResult {
    INDEX.search(read(directory, "query.txt").trim_end(), limit)
}

fn read_graph(directory: &Path, name: &str) -> Graph {
    read(directory, &format!("{name}.txt"))
        .lines()
        .skip(1)
        .map(|line| {
            line.split_whitespace()
                .filter_map(|token| token.split_once(':'))
                .map(|(id, _)| id.parse::<usize>().unwrap() - 1)
                .collect()
        })
        .collect()
}

#[test]
fn 上位文書と説明語が一致する() {
    for (directory, limit) in cases() {
        let actual: Vec<String> = search(&directory, limit)
            .hits
            .iter()
            .map(|h| format!("{} {} {}", h.group, h.keyword, h.document.map_or(1, |d| d + 2)))
            .collect();
        let expected = read(&directory, "top.txt");
        assert_eq!(actual, expected.lines().collect::<Vec<_>>(), "{}", directory.display());
    }
}

#[test]
fn 構成グラフが一致する() {
    for (directory, limit) in cases() {
        let result = search(&directory, limit);
        let vectors: Vec<_> = result.hits.into_iter().map(|h| h.contribution).collect();
        for (file, _, kind) in GRAPHS {
            let actual = graph::build(kind, &vectors, result.vocabulary);
            assert_eq!(actual, read_graph(&directory, file), "{} {file}", directory.display());
        }
    }
}

#[test]
fn 座標が一致する() {
    let mut failures = Vec::new();
    for (directory, _) in cases() {
        for (file, graph_name, _) in GRAPHS {
            let graph = read_graph(&directory, file);
            for (layout_name, kind) in LAYOUTS {
                // CEはexpの最終桁が違うだけで別の配置に収束するため、
                // 正解データと同じ数学関数を使うWindowsでだけ比較する
                if kind == LayoutType::Ce && !cfg!(windows) {
                    continue;
                }
                let expected = read(&directory, &format!("{layout_name}_{graph_name}.txt"));
                let expected: Vec<f64> =
                    expected.split_whitespace().map(|v| v.parse().unwrap()).collect();
                let actual = layout::place(kind, &graph, None, Fit::Stretch, 1);
                assert_eq!(actual.len() * 2, expected.len());
                let difference = actual
                    .iter()
                    .flatten()
                    .zip(&expected)
                    .map(|(a, b)| (a - b).abs())
                    .fold(0.0, f64::max);
                if difference > 0.01 {
                    let case = directory.file_name().unwrap().display().to_string();
                    failures.push(format!("{case} {layout_name}_{graph_name}: {difference}"));
                }
            }
        }
    }
    assert!(failures.is_empty(), "座標の最大差(px):\n{}", failures.join("\n"));
}
