//! 「追加の検討」タブ: 文書以外のグラフを、いくつかの配置方法で描いて比べる(論文にない追加の機能)。
//!
//! 評価指標は、検索結果の図と同じ`quality-metrics.js`で計算する。

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;
use std::time::Instant;

use serde::{Deserialize, Serialize};

use crate::dataset::Dataset;
use crate::graph::{path_lengths, Graph};
use crate::layout::{self, Fit, LayoutType};
use crate::overview::{self, MapLayout};
use crate::split::shuffled;
use crate::tokenizer::Tokenizer;

/// 入力できるグラフの大きさ。クロスエントロピー法が数秒で終わる範囲にする
const MAX_NODES: usize = 500;
const MAX_EDGES: usize = 5000;
/// 配置方法によっては、2点以下のグラフを計算できない
const MIN_NODES: usize = 3;
/// 共起ネットワークに使う、文書、単語、線の数。報告の11.2と同じ
const WORD_DOCUMENTS: usize = 600;
const WORDS: usize = 120;
const WORD_EDGES: usize = 240;

/// 同梱のグラフ。書式はファイルの先頭にある
static SAMPLES: LazyLock<Vec<Sample>> = LazyLock::new(|| parse_samples(include_str!("../data/graphs.txt")));

/// 同梱のグラフの説明。
#[derive(Serialize)]
pub struct Sample {
    pub name: &'static str,
    pub title: &'static str,
    pub nodes: usize,
    pub edges: usize,
    /// 作者が公開している配置を採点した値
    pub published: Vec<Published>,
    #[serde(skip)]
    graph: Graph,
}

/// 作者が公開している配置を、このアプリと同じ描画領域と定義で採点した値。
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Published {
    pub method: &'static str,
    pub neighborhood: f64,
    pub stress: f64,
    pub intruders: f64,
    pub crossings: f64,
    pub overlap_pairs: f64,
    /// 0から1
    pub hidden_share: f64,
    pub cv: f64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Request {
    /// 同梱のグラフの名前。省略したときは`edges`を使う
    #[serde(default)]
    sample: Option<String>,
    /// 1行に1本の線。結ぶ2つの点の名前を、タブ、カンマ、空白のいずれかで区切る
    #[serde(default)]
    edges: String,
    layout: String,
    #[serde(default = "default_seed")]
    seed: u32,
}

fn default_seed() -> u32 {
    1
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Reply {
    nodes: Vec<Node>,
    edges: Vec<Edge>,
    /// 最も大きなつながりに入らないため、除いた点の数
    dropped: usize,
    seconds: f64,
}

/// 点と線の形は、検索結果のグラフに合わせる(評価指標の計算を共通にするため)。
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Node {
    id: usize,
    label: String,
    cx: f64,
    cy: f64,
    r: u32,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Edge {
    x1: f64,
    y1: f64,
    x2: f64,
    y2: f64,
    source_id: usize,
    target_id: usize,
}

enum Method {
    Search(LayoutType),
    Map(MapLayout),
}

pub fn samples() -> &'static [Sample] {
    &SAMPLES
}

/// グラフを配置する。`Err`は、入力の誤りの説明。
pub fn draw(request: &Request) -> Result<Reply, String> {
    let method = LayoutType::parse(&request.layout)
        .map(Method::Search)
        .or_else(|| MapLayout::parse(&request.layout).map(Method::Map))
        .ok_or_else(|| format!("layoutの値が不正です: {}", request.layout))?;
    let entered;
    let (graph, labels, dropped) = match &request.sample {
        Some(name) => {
            let sample = samples()
                .iter()
                .find(|sample| sample.name == name)
                .ok_or_else(|| format!("グラフが見つかりません: {name}"))?;
            (&sample.graph, (0..sample.nodes).map(|i| i.to_string()).collect(), 0)
        }
        None => {
            let (graph, labels, dropped) = parse_edges(&request.edges)?;
            entered = graph;
            (&entered, labels, dropped)
        }
    };

    let start = Instant::now();
    let points = match method {
        Method::Search(kind) => layout::place(kind, graph, None, Fit::KeepAspect, request.seed),
        Method::Map(kind) => Fit::KeepAspect.apply(overview::draw(graph, kind)),
    };
    let seconds = start.elapsed().as_secs_f64();

    let nodes = labels
        .into_iter()
        .zip(&points)
        .enumerate()
        .map(|(id, (label, p))| Node { id, label, cx: p[0], cy: p[1], r: layout::RADIUS })
        .collect();
    let edges = pairs(graph)
        .map(|(i, j)| Edge {
            x1: points[i][0],
            y1: points[i][1],
            x2: points[j][0],
            y2: points[j][1],
            source_id: i,
            target_id: j,
        })
        .collect();
    Ok(Reply { nodes, edges, dropped, seconds })
}

/// 線で結ばれた組。同じ組は一度だけ返す。
fn pairs(graph: &Graph) -> impl Iterator<Item = (usize, usize)> + '_ {
    graph.iter().enumerate().flat_map(|(i, row)| row.iter().filter(move |&&j| j > i).map(move |&j| (i, j)))
}

/// 入力された線の一覧からグラフを作り、最も大きなつながりだけを残す。
///
/// 配置の計算は、すべての点がつながっていることを前提にするため。戻り値は、グラフ、点の名前、除いた点の数。
fn parse_edges(text: &str) -> Result<(Graph, Vec<String>, usize), String> {
    let mut numbers: HashMap<&str, usize> = HashMap::new();
    let mut names = Vec::new();
    let mut seen = HashSet::new();
    let mut graph: Graph = Vec::new();
    for (row, line) in text.trim_start_matches('\u{feff}').lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with(['#', '%']) {
            continue;
        }
        let fields: Vec<&str> = match [',', '\t'].into_iter().find(|&mark| line.contains(mark)) {
            Some(mark) => line.split(mark).map(str::trim).collect(),
            None => line.split_whitespace().collect(),
        };
        let [a, b, ..] = fields[..] else {
            return Err(format!("{}行目に、結ぶ2つの点の名前がありません: {line}", row + 1));
        };
        if a.is_empty() || b.is_empty() {
            return Err(format!("{}行目に、空の名前があります: {line}", row + 1));
        }
        let [i, j] = [a, b].map(|name| {
            *numbers.entry(name).or_insert_with(|| {
                names.push(name.to_owned());
                graph.push(Vec::new());
                names.len() - 1
            })
        });
        if i != j && seen.insert((i.min(j), i.max(j))) {
            graph[i].push(j);
            graph[j].push(i);
        }
        if names.len() > MAX_NODES || seen.len() > MAX_EDGES {
            return Err(format!("グラフが大きすぎます。点は{MAX_NODES}個、線は{MAX_EDGES}本までです。"));
        }
    }

    let mut largest: Vec<usize> = Vec::new();
    let mut visited = vec![false; graph.len()];
    for start in 0..graph.len() {
        if visited[start] {
            continue;
        }
        let distance = path_lengths(&graph, start);
        let group: Vec<usize> = (0..graph.len()).filter(|&i| distance[i].is_some()).collect();
        group.iter().for_each(|&i| visited[i] = true);
        if group.len() > largest.len() {
            largest = group;
        }
    }
    if largest.len() < MIN_NODES {
        return Err(format!("線でつながった点が{MIN_NODES}個以上必要です。"));
    }
    let position: HashMap<usize, usize> = largest.iter().enumerate().map(|(new, &old)| (old, new)).collect();
    let kept = largest.iter().map(|&old| graph[old].iter().map(|j| position[j]).collect()).collect();
    let labels = largest.iter().map(|&old| names[old].clone()).collect();
    Ok((kept, labels, names.len() - largest.len()))
}

/// 検索対象のデータから、共起ネットワークの線の一覧を作る。書式は[`Request::edges`]と同じ。
///
/// 無作為に選んだ文書で、よく出る名詞か英単語を、同じ文書に出る度合い(Jaccard係数)の大きい順に結ぶ。
/// 3割を超える文書に出る単語は、どの話題にも出るため使わない。
pub fn word_network(dataset: &Dataset, tokenizer: &Tokenizer, seed: u32) -> Result<String, String> {
    let index = &dataset.index;
    let documents: Vec<usize> = shuffled(index.len(), seed).into_iter().take(WORD_DOCUMENTS).collect();
    let mut appears: HashMap<u32, Vec<usize>> = HashMap::new();
    for &document in &documents {
        for &(term, _) in &index.counts()[document] {
            appears.entry(term).or_default().push(document);
        }
    }
    let word = |term: u32| index.words()[term as usize].as_str();
    let is_usable = |word: &str| {
        word.chars().count() >= 2
            && word.chars().all(char::is_alphanumeric)
            && word.chars().any(char::is_alphabetic)
            && tokenizer.is_topic_word(word)
    };
    let mut terms: Vec<(u32, HashSet<usize>)> = appears
        .into_iter()
        .filter(|(term, found)| found.len() >= 3 && found.len() * 10 <= documents.len() * 3 && is_usable(word(*term)))
        .map(|(term, found)| (term, found.into_iter().collect()))
        .collect();
    terms.sort_by(|a, b| b.1.len().cmp(&a.1.len()).then(a.0.cmp(&b.0)));
    terms.truncate(WORDS);
    let mut pairs = Vec::new();
    for (i, (_, a)) in terms.iter().enumerate() {
        for (k, (_, b)) in terms.iter().enumerate().skip(i + 1) {
            let common = a.intersection(b).count();
            if common > 0 {
                pairs.push((common as f64 / (a.len() + b.len() - common) as f64, i, k));
            }
        }
    }
    pairs.sort_by(|a, b| b.0.total_cmp(&a.0).then((a.1, a.2).cmp(&(b.1, b.2))));
    pairs.truncate(WORD_EDGES);
    if pairs.len() < MIN_NODES {
        return Err("一緒に出てくる単語が少なく、共起ネットワークを作れません。".to_owned());
    }
    Ok(pairs.iter().map(|&(_, i, k)| format!("{}\t{}\n", word(terms[i].0), word(terms[k].0))).collect())
}

/// 同梱のファイルを読む。内容はテストで確かめるため、書式の誤りは異常終了にする。
fn parse_samples(text: &'static str) -> Vec<Sample> {
    let mut samples: Vec<Sample> = Vec::new();
    for line in text.lines().filter(|line| !line.starts_with('#')) {
        if let Some(head) = line.strip_prefix("@ ") {
            let (name, title) = head.split_once('|').expect("グラフの説明がありません");
            samples.push(Sample { name, title, nodes: 0, edges: 0, published: Vec::new(), graph: Vec::new() });
            continue;
        }
        let sample = samples.last_mut().expect("グラフの名前がありません");
        if let Some(row) = line.strip_prefix("= ") {
            let (method, values) = row.split_once(' ').expect("採点の値がありません");
            let v: Vec<f64> = values.split(' ').map(|v| v.parse().expect("数値ではありません")).collect();
            sample.published.push(Published {
                method,
                neighborhood: v[0],
                stress: v[1],
                intruders: v[2],
                crossings: v[3],
                overlap_pairs: v[4],
                hidden_share: v[5] / 100.0,
                cv: v[6],
            });
            continue;
        }
        let (i, j) = line.split_once(' ').expect("線の両端がありません");
        let [i, j] = [i, j].map(|v| v.parse::<usize>().expect("点の番号ではありません"));
        if sample.graph.len() <= i.max(j) {
            sample.graph.resize(i.max(j) + 1, Vec::new());
        }
        sample.graph[i].push(j);
        sample.graph[j].push(i);
        sample.nodes = sample.graph.len();
        sample.edges += 1;
    }
    samples
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(sample: Option<&str>, edges: &str, layout: &str) -> Request {
        Request { sample: sample.map(str::to_owned), edges: edges.to_owned(), layout: layout.to_owned(), seed: 1 }
    }

    #[test]
    fn 同梱のグラフはすべてつながっている() {
        assert_eq!(samples().len(), 10);
        for sample in samples() {
            assert!((MIN_NODES..=MAX_NODES).contains(&sample.nodes), "{}", sample.name);
            assert!(path_lengths(&sample.graph, 0).iter().all(Option::is_some), "{}", sample.name);
            assert_eq!(pairs(&sample.graph).count(), sample.edges, "{}", sample.name);
            let methods: Vec<_> = sample.published.iter().map(|p| p.method).collect();
            assert_eq!(methods, ["tsNET", "t-FDP"], "{}", sample.name);
        }
    }

    #[test]
    fn 混合法はばねモデル法よりつながった点を近くに置く() {
        let graph = &samples().iter().find(|sample| sample.name == "lesmis").unwrap().graph;
        let score = |layout| {
            let reply = draw(&request(Some("lesmis"), "", layout)).unwrap();
            let points: Vec<_> = reply.nodes.iter().map(|node| [node.cx, node.cy]).collect();
            overview::evaluate(graph, &points)
        };
        let (kk, kkce, stress) = (score("KK"), score("KKCE"), score("SGD"));
        assert!(kkce.neighborhood.unwrap() > kk.neighborhood.unwrap() + 0.05);
        // ストレス最小化法は、ばねモデル法と同じくらいストレスが小さい
        assert!(stress.stress.unwrap() < kk.stress.unwrap() + 0.01);
    }

    /// 引力と反発力の釣り合いを誤ると、点が密集してストレスが大きくなる。
    #[test]
    fn t_fdpは作者が公開している配置と同じくらいの評価になる() {
        for sample in samples().iter().filter(|sample| sample.nodes < 300) {
            let reply = draw(&request(Some(sample.name), "", "TFDP")).unwrap();
            let points: Vec<_> = reply.nodes.iter().map(|node| [node.cx, node.cy]).collect();
            let own = overview::evaluate(&sample.graph, &points);
            let published = sample.published.iter().find(|p| p.method == "t-FDP").unwrap();
            assert!((own.neighborhood.unwrap() - published.neighborhood).abs() < 0.05, "{}", sample.name);
            assert!((own.stress.unwrap() - published.stress).abs() < 0.03, "{}", sample.name);
        }
    }

    #[test]
    fn すべての配置方法で描画領域に収まる() {
        for layout in ["SE", "MDS", "CE", "KK", "KKCE", "PMDS", "SGD", "TFDP"] {
            let reply = draw(&request(None, "a b\nb c\nc a\nc d", layout)).unwrap();
            assert_eq!((reply.nodes.len(), reply.edges.len()), (4, 4), "{layout}");
            for node in &reply.nodes {
                assert!((0.0..=layout::WIDTH).contains(&node.cx) && (0.0..=layout::HEIGHT).contains(&node.cy), "{layout}");
            }
        }
    }

    #[test]
    fn 入力した線から最も大きなつながりを取り出す() {
        let text = "\u{feff}# 見出し\n東京,大阪,3\n大阪\t京都\n京都 東京\n東京 大阪\n東京 東京\n\nx y\n";
        let (graph, labels, dropped) = parse_edges(text).unwrap();
        assert_eq!(labels, ["東京", "大阪", "京都"]);
        assert_eq!(graph, [vec![1, 2], vec![0, 2], vec![1, 0]]);
        assert_eq!(dropped, 2);
    }

    #[test]
    fn 誤った入力は理由を返す() {
        let error = |edges: &str| draw(&request(None, edges, "KK")).err().unwrap();
        assert!(error("").contains("3個以上"));
        assert!(error("a b\nc d").contains("3個以上"));
        assert!(error("a b\nc").contains("2行目"));
        assert!(error("a,,b").contains("空の名前"));
        let line: String = (0..=MAX_NODES).map(|i| format!("{i} {}\n", i + 1)).collect();
        assert!(error(&line).contains("大きすぎます"));
        assert!(draw(&request(None, "a b\nb c", "XX")).err().unwrap().contains("layout"));
        assert!(draw(&request(Some("なし"), "", "KK")).err().unwrap().contains("見つかりません"));
    }
}
