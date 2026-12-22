//! コーパス全体の地図(おまけの機能)。
//!
//! 論文の研究(検索結果の構造の可視化)とは別の機能。検索対象の全文書を1枚の地図に配置する。
//! 全文書のTF-IDFベクトルから相互K近傍グラフを作り、大規模グラフ向けの手法で配置する。
//! 評価には論文のcvとonではなく、大規模グラフの配置の比較でよく使われる指標を使う。

use std::collections::HashMap;
use std::sync::{Arc, OnceLock};
use std::time::Instant;

use nalgebra::DMatrix;
use serde::Serialize;

use crate::rng::Rng;
use crate::search::{Index, Vector};
use crate::tokenizer::Tokenizer;
use crate::topics::Topics;

/// 各文書について、近傍の候補にする文書の数
pub const NEIGHBORS: usize = 10;
/// ピボットの数(PivotMDSとスパースストレス法で共通)
const PIVOTS: usize = 200;
/// 評価と表示に使う描画領域。縦横比を保ったまま、この範囲に収める
pub const WIDTH: f64 = 1600.0;
pub const HEIGHT: f64 = 900.0;
/// 重なりの評価に使うノードの半径。地図の全体表示でのノードの大きさ
pub const RADIUS: f64 = 3.0;
/// 地図にできる文書数の上限。計算時間が文書数のほぼ2乗で増えるため、これを超えるデータは計算しない
/// (短い投稿4万件のPivotMDSで約5秒、8万件で約17秒)
pub const MAX_DOCUMENTS: usize = 50_000;
/// 色分けに使う分類の上限。名前から推定した分類がこれを超えるときは分類しない。
/// データの分類がこれを超えるときは、文書の少ない分類を「その他」にまとめる
pub const MAX_GROUPS: usize = 20;
/// 地図はいつも同じ配置にするため、乱数の種を固定する
const SEED: u32 = 1;

type Point = [f64; 2];

/// 地図の配置方法。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MapLayout {
    /// PivotMDS(Brandes, Pich 2006)
    PivotMds,
    /// スパースストレス法(Ortmannら 2016)を、確率的勾配降下法(Zhengら 2019)で最小化する
    SparseStress,
    /// t-FDP(Zhongら 2024)。反発力はBarnes-Hut法で近似する
    TFdp,
}

impl MapLayout {
    pub const ALL: [MapLayout; 3] = [
        MapLayout::PivotMds,
        MapLayout::SparseStress,
        MapLayout::TFdp,
    ];

    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.code() == name)
    }

    pub fn code(self) -> &'static str {
        match self {
            MapLayout::PivotMds => "PMDS",
            MapLayout::SparseStress => "SGD",
            MapLayout::TFdp => "TFDP",
        }
    }

    fn slot(self) -> usize {
        self as usize
    }
}

/// 全文書をつないだグラフと、色分けの分類。
pub struct Corpus {
    /// 隣接リスト
    pub graph: Vec<Vec<usize>>,
    /// 線で結ぶ文書の組(小さい番号が先)
    pub edges: Vec<(usize, usize)>,
    /// `edges`の順に並ぶ、2つの文書のコサイン類似度。似ていない文書をつなぐために加えた線では0
    pub weights: Vec<f64>,
    /// 互いに近傍である組の数
    pub mutual_edges: usize,
    /// 全体をつなぐために加えた組の数
    pub added_edges: usize,
    /// 文書ごとの分類の番号
    pub groups: Vec<usize>,
    /// 分類の名前。文書数の多い順
    pub group_names: Vec<String>,
    /// グラフの作成にかかった秒数
    pub seconds: f64,
}

/// 配置の評価。値は`evaluate`を参照。
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Metrics {
    pub stress: Option<f64>,
    pub neighborhood: Option<f64>,
    pub overlap: f64,
}

/// 1つの配置方法の結果。
pub struct MapResult {
    pub layout: MapLayout,
    /// 描画領域(`WIDTH`×`HEIGHT`)に収めた座標
    pub points: Vec<Point>,
    /// 配置の計算にかかった秒数。PivotMDSによる初期配置の時間は含めない
    pub seconds: f64,
    pub metrics: Metrics,
    /// 縮尺を合わせる前の座標。ほかの手法の初期配置に使う
    raw: Vec<Point>,
}

/// 色分けに使う、文書の名前と分類。
#[derive(Clone, Copy)]
pub struct Labels<'a> {
    pub names: &'a [String],
    /// データの分類(なければ空文字列)。`None`なら名前から推定する
    pub categories: Option<&'a [String]>,
}

/// 計算結果の保存場所。最初に要求されたときに計算し、以後は同じ結果を返す。
#[derive(Default)]
pub struct MapCache {
    corpus: OnceLock<Arc<Corpus>>,
    pivots: OnceLock<Arc<Pivots>>,
    layouts: [OnceLock<Arc<MapResult>>; 3],
    topics: OnceLock<Arc<Topics>>,
}

impl MapCache {
    pub fn corpus(&self, index: &Index, labels: Labels) -> Arc<Corpus> {
        self.corpus
            .get_or_init(|| Arc::new(Corpus::build(index, labels)))
            .clone()
    }

    /// 自動で分けた話題。配置方法によらず同じになる。
    pub fn topics(&self, index: &Index, labels: Labels, tokenizer: &Tokenizer) -> Arc<Topics> {
        let corpus = self.corpus(index, labels);
        self.topics.get_or_init(|| Arc::new(Topics::build(&corpus, index, tokenizer))).clone()
    }

    pub fn layout(&self, index: &Index, labels: Labels, kind: MapLayout) -> Arc<MapResult> {
        if let Some(result) = self.layouts[kind.slot()].get() {
            return result.clone();
        }
        let corpus = self.corpus(index, labels);
        let pivots = self
            .pivots
            .get_or_init(|| Arc::new(Pivots::new(&corpus.graph, PIVOTS)))
            .clone();
        let initial = match kind {
            MapLayout::PivotMds => None,
            _ => Some(self.layout(index, labels, MapLayout::PivotMds)),
        };
        self.layouts[kind.slot()]
            .get_or_init(|| {
                let start = Instant::now();
                let raw = match (kind, &initial) {
                    (MapLayout::PivotMds, _) => pivot_mds(&pivots, corpus.graph.len()),
                    (MapLayout::SparseStress, Some(initial)) => {
                        sparse_stress(&corpus.graph, &pivots, &initial.raw)
                    }
                    (MapLayout::TFdp, Some(initial)) => t_fdp(&corpus.graph, &initial.raw),
                    _ => unreachable!(),
                };
                let seconds = start.elapsed().as_secs_f64();
                let points = fit(&raw);
                let metrics = evaluate(&corpus.graph, &points);
                Arc::new(MapResult {
                    layout: kind,
                    points,
                    seconds,
                    metrics,
                    raw,
                })
            })
            .clone()
    }
}

impl Corpus {
    pub fn build(index: &Index, labels: Labels) -> Self {
        let start = Instant::now();
        let vectors = index.document_vectors();
        let n = vectors.len();
        let neighbors = nearest(&vectors, index.vocabulary(), NEIGHBORS);
        let is_neighbor = |i: usize, j: usize| neighbors[i].iter().any(|&(k, _)| k == j);

        let mut sets = Sets::new(n);
        let mut edges = Vec::new();
        let mut weights = Vec::new();
        for (i, row) in neighbors.iter().enumerate() {
            for &(j, similarity) in row {
                if i < j && is_neighbor(j, i) {
                    edges.push((i, j));
                    weights.push(similarity);
                    sets.union(i, j);
                }
            }
        }
        let mutual_edges = edges.len();

        // 互いに近傍ではない組を類似度の高い順に調べ、別々の塊をつなぐものだけを加える
        // (近傍の組に限った最小全域木。相互K近傍グラフは、それだけでは全体がつながらない)
        let mut candidates: Vec<(usize, usize, f64)> = neighbors
            .iter()
            .enumerate()
            .flat_map(|(i, row)| row.iter().map(move |&(j, s)| (i.min(j), i.max(j), s)))
            .collect();
        candidates.sort_by(|a, b| b.2.total_cmp(&a.2).then(a.0.cmp(&b.0)).then(a.1.cmp(&b.1)));
        for (i, j, similarity) in candidates {
            if sets.union(i, j) {
                edges.push((i, j));
                weights.push(similarity);
            }
        }
        // 似ている文書が1つもない文書は、最も大きな塊につなぐ
        if let Some(root) = (0..n).max_by_key(|&i| (sets.size(i), std::cmp::Reverse(i))) {
            for i in 0..n {
                if sets.union(root, i) {
                    edges.push((root.min(i), root.max(i)));
                    weights.push(0.0);
                }
            }
        }
        let added_edges = edges.len() - mutual_edges;

        let mut graph = vec![Vec::new(); n];
        for &(i, j) in &edges {
            graph[i].push(j);
            graph[j].push(i);
        }
        let (groups, group_names) = match labels.categories {
            Some(categories) => groups_by_category(categories),
            None => groups(labels.names),
        };
        Self {
            graph,
            edges,
            weights,
            mutual_edges,
            added_edges,
            groups,
            group_names,
            seconds: start.elapsed().as_secs_f64(),
        }
    }
}

/// 各文書について、コサイン類似度が0より大きい文書を高い順に最大`k`件求める。
///
/// 単語ごとに、その単語を含む文書の一覧(転置索引)を使って類似度を足し合わせる。
/// 文書を複数のスレッドに分けて計算する。
fn nearest(vectors: &[Vector], vocabulary: usize, k: usize) -> Vec<Vec<(usize, f64)>> {
    let n = vectors.len();
    let mut postings: Vec<Vec<(u32, f64)>> = vec![Vec::new(); vocabulary];
    for (document, vector) in vectors.iter().enumerate() {
        for &(term, weight) in vector {
            postings[term as usize].push((document as u32, weight));
        }
    }
    let threads = std::thread::available_parallelism()
        .map_or(1, |c| c.get())
        .clamp(1, n.max(1));
    let mut result = vec![Vec::new(); n];
    std::thread::scope(|scope| {
        let workers: Vec<_> = (0..threads)
            .map(|t| {
                let postings = &postings;
                scope.spawn(move || {
                    let mut scores = vec![0.0f64; n];
                    let mut found = Vec::new();
                    for i in (t..n).step_by(threads) {
                        for &(term, weight) in &vectors[i] {
                            for &(document, other) in &postings[term as usize] {
                                scores[document as usize] += weight * other;
                            }
                        }
                        scores[i] = 0.0;
                        let mut top: Vec<(usize, f64)> = Vec::with_capacity(k + 1);
                        for (j, score) in scores.iter_mut().enumerate() {
                            let s = std::mem::take(score);
                            if s > 0.0 && (top.len() < k || s > top[top.len() - 1].1) {
                                // 同点は番号の小さい文書を先にする
                                let at = top.partition_point(|&(_, x)| x >= s);
                                top.insert(at, (j, s));
                                top.truncate(k);
                            }
                        }
                        found.push((i, top));
                    }
                    found
                })
            })
            .collect();
        for worker in workers {
            for (i, top) in worker.join().expect("近傍の計算が異常終了しました") {
                result[i] = top;
            }
        }
    });
    result
}

/// 互いに素な集合(Union-Find)。
struct Sets {
    parent: Vec<usize>,
    size: Vec<usize>,
}

impl Sets {
    fn new(n: usize) -> Self {
        Self {
            parent: (0..n).collect(),
            size: vec![1; n],
        }
    }

    fn find(&mut self, mut i: usize) -> usize {
        while self.parent[i] != i {
            self.parent[i] = self.parent[self.parent[i]];
            i = self.parent[i];
        }
        i
    }

    fn size(&mut self, i: usize) -> usize {
        let root = self.find(i);
        self.size[root]
    }

    /// 別々の集合だった場合だけ合併し、`true`を返す。
    fn union(&mut self, a: usize, b: usize) -> bool {
        let (mut a, mut b) = (self.find(a), self.find(b));
        if a == b {
            return false;
        }
        if self.size[a] < self.size[b] {
            std::mem::swap(&mut a, &mut b);
        }
        self.parent[b] = a;
        self.size[a] += self.size[b];
        true
    }
}

/// ファイル名から色分けの分類を決める。
///
/// 拡張子と末尾の「-数字」「_数字」を除いた部分を分類名にする
/// (例: `it-life-hack-6292880.txt`は`it-life-hack`)。分類が2〜20個にならない場合や、
/// 1割を超える文書が形式に合わない場合は、すべて同じ分類にする。
pub fn groups(names: &[String]) -> (Vec<usize>, Vec<String>) {
    let keys: Vec<Option<String>> = names.iter().map(|name| group_key(name)).collect();
    let keys: Vec<Option<&str>> = keys.iter().map(Option::as_deref).collect();
    let kinds = count(&keys).len();
    let unmatched = keys.iter().filter(|key| key.is_none()).count();
    if kinds < 2 || kinds > MAX_GROUPS || unmatched * 10 > names.len() {
        return everything(names.len());
    }
    assign(&keys, MAX_GROUPS)
}

/// データの分類(CSVの列やフォルダ名)から色分けの分類を決める。
///
/// 文書の多い順に並べ、`MAX_GROUPS`を超える分類と、分類のない文書は「その他」にまとめる。
pub fn groups_by_category(categories: &[String]) -> (Vec<usize>, Vec<String>) {
    let keys: Vec<Option<&str>> =
        categories.iter().map(|c| Some(c.as_str()).filter(|c| !c.is_empty())).collect();
    let kinds = count(&keys).len();
    if kinds == 0 {
        return everything(categories.len());
    }
    assign(&keys, if kinds > MAX_GROUPS { MAX_GROUPS - 1 } else { MAX_GROUPS })
}

fn everything(n: usize) -> (Vec<usize>, Vec<String>) {
    (vec![0; n], vec!["すべての文書".to_owned()])
}

fn count<'a>(keys: &[Option<&'a str>]) -> HashMap<&'a str, usize> {
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for key in keys.iter().flatten() {
        *counts.entry(key).or_default() += 1;
    }
    counts
}

/// 文書の多い順に最大`keep`個の分類に番号を振り、残りと分類のない文書を「その他」にする。
fn assign(keys: &[Option<&str>], keep: usize) -> (Vec<usize>, Vec<String>) {
    let mut order: Vec<(&str, usize)> = count(keys).into_iter().collect();
    order.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    order.truncate(keep);
    let mut group_names: Vec<String> = order.iter().map(|&(name, _)| name.to_owned()).collect();
    let position: HashMap<&str, usize> =
        order.iter().enumerate().map(|(i, &(name, _))| (name, i)).collect();
    let other = group_names.len();
    let groups: Vec<usize> = keys
        .iter()
        .map(|key| key.and_then(|key| position.get(key).copied()).unwrap_or(other))
        .collect();
    if groups.contains(&other) {
        group_names.push("その他".to_owned());
    }
    (groups, group_names)
}

fn group_key(name: &str) -> Option<String> {
    let stem = match name.rfind('.') {
        Some(p) if p > 0 => &name[..p],
        _ => name,
    };
    let head = stem.trim_end_matches(|c: char| c.is_ascii_digit());
    if head.len() == stem.len() {
        return None;
    }
    let head = head.strip_suffix(['-', '_'])?;
    (!head.is_empty()).then(|| head.to_owned())
}

/// 幅優先探索で、`start`からの最短経路長(線の本数)を求める。届かない文書は`u32::MAX`。
fn hops(graph: &[Vec<usize>], start: usize, distance: &mut Vec<u32>, queue: &mut Vec<usize>) {
    distance.clear();
    distance.resize(graph.len(), u32::MAX);
    queue.clear();
    distance[start] = 0;
    queue.push(start);
    let mut head = 0;
    while head < queue.len() {
        let i = queue[head];
        head += 1;
        for &j in &graph[i] {
            if distance[j] == u32::MAX {
                distance[j] = distance[i] + 1;
                queue.push(j);
            }
        }
    }
}

/// ピボット(基準にする文書)と、各ピボットから全文書までの最短経路長。
struct Pivots {
    nodes: Vec<usize>,
    /// `distance[c][i]`は、`c`番目のピボットから文書`i`までの最短経路長
    distance: Vec<Vec<u32>>,
}

impl Pivots {
    /// 既に選んだピボットから最も遠い文書を、次のピボットにする(max-min法)。
    fn new(graph: &[Vec<usize>], count: usize) -> Self {
        let n = graph.len();
        let mut nodes = Vec::new();
        let mut distance = Vec::new();
        let mut closest = vec![u32::MAX; n];
        let mut queue = Vec::new();
        let mut next = (0..n)
            .max_by_key(|&i| (graph[i].len(), std::cmp::Reverse(i)))
            .unwrap_or(0);
        for _ in 0..count.min(n) {
            let mut row = Vec::new();
            hops(graph, next, &mut row, &mut queue);
            for (c, &d) in closest.iter_mut().zip(&row) {
                *c = (*c).min(d);
            }
            nodes.push(next);
            distance.push(row);
            match (0..n).max_by_key(|&i| (closest[i], std::cmp::Reverse(i))) {
                Some(i) if closest[i] > 0 => next = i,
                _ => break,
            }
        }
        Self { nodes, distance }
    }
}

/// PivotMDS。ピボットとの距離だけを使う古典的MDSの近似。
///
/// 距離の2乗を二重中心化した n×k 行列 C について、CᵀC の固有ベクトルのうち
/// 固有値の大きい2本を v1, v2 とし、C v1 と C v2 を座標にする。
fn pivot_mds(pivots: &Pivots, n: usize) -> Vec<Point> {
    let k = pivots.nodes.len();
    if n < 3 || k < 2 {
        return (0..n).map(|i| [i as f64, 0.0]).collect();
    }
    let square = |c: usize, i: usize| {
        let d = pivots.distance[c][i];
        // 届かない文書はないはずだが、念のため最大の距離として扱う
        let d = if d == u32::MAX {
            n as f64
        } else {
            f64::from(d)
        };
        d * d
    };
    let column: Vec<f64> = (0..k)
        .map(|c| (0..n).map(|i| square(c, i)).sum::<f64>() / n as f64)
        .collect();
    let row: Vec<f64> = (0..n)
        .map(|i| (0..k).map(|c| square(c, i)).sum::<f64>() / k as f64)
        .collect();
    let total = column.iter().sum::<f64>() / k as f64;
    let centered = DMatrix::from_fn(n, k, |i, c| {
        -0.5 * (square(c, i) - row[i] - column[c] + total)
    });
    let eigen = (centered.transpose() * &centered).symmetric_eigen();
    let mut order: Vec<usize> = (0..k).collect();
    order.sort_by(|&a, &b| eigen.eigenvalues[b].total_cmp(&eigen.eigenvalues[a]));
    let axis = |m: usize| &centered * eigen.eigenvectors.column(order[m]);
    let (x, y) = (axis(0), axis(1));
    (0..n).map(|i| [x[i], y[i]]).collect()
}

/// 小さなグラフを配置する(「追加の検討」タブで使う)。`graph`は連結であること。
///
/// 全部の点をピボットにするため、PivotMDSは古典的MDSと同じになり、スパースストレス法は
/// 全組のストレスを小さくする。座標は描画領域に合わせていない。
pub fn draw(graph: &[Vec<usize>], kind: MapLayout) -> Vec<Point> {
    let pivots = Pivots::new(graph, graph.len());
    let initial = pivot_mds(&pivots, graph.len());
    match kind {
        MapLayout::PivotMds => initial,
        MapLayout::SparseStress => sparse_stress(graph, &pivots, &initial),
        MapLayout::TFdp => t_fdp_exact(graph, &initial),
    }
}

/// 小さなグラフ用のt-FDP。反発力を近似せず、力の式、係数、移動の手順を作者の公開コードに合わせる。
///
/// 引力は α(b d + β d/(1+d²))、反発力は d/(1+d²)^γ で、全体を1/α倍して使う。bは線の両端の
/// 次数で決まる重みで、相手の次数が大きいほど強く引かれる。乱数による揺らぎは加えない。
///
/// 地図で使う[`t_fdp`]は、近距離の引力の係数がαβではなくβになっており、論文より10倍強く引き合う。
fn t_fdp_exact(graph: &[Vec<usize>], initial: &[Point]) -> Vec<Point> {
    const ALPHA: f64 = 0.1;
    const BETA: f64 = 8.0;
    const ITERATIONS: usize = 300;
    /// 1回ごとに引き継ぐ移動量の割合
    const MOMENTUM: f64 = 0.6;
    let n = graph.len();
    let mut points = prepare(graph, initial);
    let degree = graph.iter().map(Vec::len).sum::<usize>() as f64 / n as f64;
    // 線の多いグラフでは、力の合計が大きくなるので移動量を小さくする
    let shrink = if degree >= 50.0 { 0.01 } else if degree >= 15.0 { 0.1 } else { 1.0 };
    // 力に掛ける倍率を、300回で最初の約50分の1まで小さくする
    let decay = 1.0 - 0.02f64.powf(1.0 / ITERATIONS as f64);
    let mut rate = shrink;
    let mut moves = vec![[0.0; 2]; n];
    for _ in 0..ITERATIONS {
        let mut forces = vec![[0.0; 2]; n];
        for i in 0..n {
            // 引力は、前回の移動を続けたと仮定した位置で求める
            for &j in &graph[i] {
                let d = [0, 1].map(|h| points[j][h] + moves[j][h] - points[i][h] - moves[i][h]);
                let bias = graph[j].len() as f64 / (graph[i].len() + graph[j].len()) as f64;
                let pull = bias + BETA / (1.0 + d[0] * d[0] + d[1] * d[1]);
                forces[i][0] += pull * d[0];
                forces[i][1] += pull * d[1];
            }
            for j in 0..n {
                let d = [0, 1].map(|h| points[i][h] - points[j][h]);
                let push = (1.0 + d[0] * d[0] + d[1] * d[1]).powi(-2) / ALPHA;
                forces[i][0] += push * d[0];
                forces[i][1] += push * d[1];
            }
        }
        for i in 0..n {
            for h in 0..2 {
                moves[i][h] += rate * forces[i][h];
            }
            let limit = 1.0 / moves[i][0].hypot(moves[i][1]).max(1.0);
            for h in 0..2 {
                points[i][h] += limit * moves[i][h];
                moves[i][h] *= MOMENTUM;
            }
        }
        rate += (0.01 * shrink - rate) * decay;
    }
    points
}

/// 線の長さの平均が1になるように拡大・縮小し、ごく小さなずれを加える。
///
/// PivotMDSでは、つながり方が同じ文書(同じ文書だけにつながる文書など)が同じ座標になる。
/// そのままでは、互いに押し合う力が働かず離れないため、少しずらしておく。
fn prepare(graph: &[Vec<usize>], initial: &[Point]) -> Vec<Point> {
    let (mut sum, mut count) = (0.0, 0usize);
    for (i, row) in graph.iter().enumerate() {
        for &j in row.iter().filter(|&&j| j > i) {
            sum += distance(initial[i], initial[j]);
            count += 1;
        }
    }
    let scale = if count > 0 && sum > 0.0 {
        count as f64 / sum
    } else {
        1.0
    };
    let mut rng = Rng::new(SEED);
    let mut jitter = || (f64::from(rng.next()) / 32767.0 - 0.5) * 0.02;
    initial
        .iter()
        .map(|p| [p[0] * scale + jitter(), p[1] * scale + jitter()])
        .collect()
}

fn distance(a: Point, b: Point) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

/// スパースストレス法(Ortmann, Klimenta, Brandes 2016)。
///
/// 線で結ばれた組には最短経路長1を、それ以外は全組の代わりにピボットとの組だけを使う。
/// ピボットpとの組の重みは、pの受け持ち範囲(pが最も近いピボットである文書)のうち、
/// pから d/2 以内にある文書の数 s を使って s/d² とする。最小化には、
/// 確率的勾配降下法(Zheng, Pawar, Goodman 2019)の学習率の決め方を使う。
fn sparse_stress(graph: &[Vec<usize>], pivots: &Pivots, initial: &[Point]) -> Vec<Point> {
    struct Term {
        i: usize,
        j: usize,
        length: f64,
        weight: f64,
        /// 両端を動かすかどうか。ピボットとの組では、ピボット側は動かさない
        both: bool,
    }
    let n = graph.len();
    let mut points = prepare(graph, initial);
    let k = pivots.nodes.len();
    if n < 2 || k == 0 {
        return points;
    }
    let owner: Vec<usize> = (0..n)
        .map(|i| {
            (0..k)
                .min_by_key(|&c| (pivots.distance[c][i], c))
                .unwrap_or(0)
        })
        .collect();
    let mut region: Vec<Vec<u32>> = vec![Vec::new(); k];
    for (i, &c) in owner.iter().enumerate() {
        region[c].push(pivots.distance[c][i]);
    }
    region.iter_mut().for_each(|r| r.sort_unstable());

    let mut terms = Vec::new();
    for (i, row) in graph.iter().enumerate() {
        for &j in row.iter().filter(|&&j| j > i) {
            terms.push(Term {
                i,
                j,
                length: 1.0,
                weight: 1.0,
                both: true,
            });
        }
    }
    for (c, &pivot) in pivots.nodes.iter().enumerate() {
        for i in 0..n {
            let d = pivots.distance[c][i];
            if i == pivot || d <= 1 || d == u32::MAX {
                continue;
            }
            let length = f64::from(d);
            let s = region[c]
                .partition_point(|&x| f64::from(x) <= length / 2.0)
                .max(1);
            terms.push(Term {
                i,
                j: pivot,
                length,
                weight: s as f64 / (length * length),
                both: false,
            });
        }
    }

    const ITERATIONS: usize = 50;
    const EPSILON: f64 = 0.1;
    let w_min = terms.iter().map(|t| t.weight).fold(f64::INFINITY, f64::min);
    let w_max = terms.iter().map(|t| t.weight).fold(0.0, f64::max);
    let (eta_max, eta_min) = (1.0 / w_min, EPSILON / w_max);
    let decay = (eta_max / eta_min).ln() / (ITERATIONS - 1) as f64;
    let mut rng = Rng::new(SEED);
    for t in 0..ITERATIONS {
        let eta = eta_max * (-decay * t as f64).exp();
        shuffle(&mut terms, &mut rng);
        for term in &terms {
            let (a, b) = (points[term.i], points[term.j]);
            let (dx, dy) = (a[0] - b[0], a[1] - b[1]);
            let length = dx.hypot(dy);
            if length < 1e-12 {
                continue;
            }
            let mu = (term.weight * eta).min(1.0);
            let r = (length - term.length) / length;
            if term.both {
                let (mx, my) = (mu * r * dx / 2.0, mu * r * dy / 2.0);
                points[term.i] = [a[0] - mx, a[1] - my];
                points[term.j] = [b[0] + mx, b[1] + my];
            } else {
                points[term.i] = [a[0] - mu * r * dx, a[1] - mu * r * dy];
            }
        }
    }
    points
}

/// フィッシャー–イェーツ法で並べ替える。
fn shuffle<T>(items: &mut [T], rng: &mut Rng) {
    for i in (1..items.len()).rev() {
        let r = (rng.next() << 15) | rng.next();
        items.swap(i, r as usize % (i + 1));
    }
}

/// t-FDP(Zhong, Xue, Zhang, Zhang, Ren, Chen, Deussen 2024)。
///
/// 線で結ばれた組には引力 α d + β d/(1+d²) を、すべての組には反発力 d/(1+d²)^γ を働かせる。
/// 係数はα=0.1, β=8, γ=2。論文の式は α(d + β d/(1+d²)) なので、近距離の引力は論文の10倍になっている
/// (論文に合わせた計算は[`t_fdp_exact`])。反発力は、論文でも比較されている
/// Barnes-Hut法で近似する。移動量の上限を少しずつ小さくして収束させる。
fn t_fdp(graph: &[Vec<usize>], initial: &[Point]) -> Vec<Point> {
    const ALPHA: f64 = 0.1;
    const BETA: f64 = 8.0;
    const ITERATIONS: usize = 300;
    const RATE: f64 = 0.1;
    let mut points = prepare(graph, initial);
    let n = points.len();
    if n < 2 {
        return points;
    }
    let threads = std::thread::available_parallelism()
        .map_or(1, |c| c.get())
        .clamp(1, n);
    let mut forces = vec![[0.0; 2]; n];
    for t in 0..ITERATIONS {
        let tree = Tree::new(&points);
        let limit = 1.0 - 0.98 * t as f64 / (ITERATIONS - 1) as f64;
        let chunk = n.div_ceil(threads);
        std::thread::scope(|scope| {
            for (part, out) in forces.chunks_mut(chunk).enumerate() {
                let (tree, points) = (&tree, &points);
                scope.spawn(move || {
                    for (offset, force) in out.iter_mut().enumerate() {
                        let i = part * chunk + offset;
                        let p = points[i];
                        let mut f = tree.repulsion(p, THETA);
                        for &j in &graph[i] {
                            let (dx, dy) = (points[j][0] - p[0], points[j][1] - p[1]);
                            let d = dx.hypot(dy);
                            if d > 1e-12 {
                                let pull = ALPHA * d + BETA * d / (1.0 + d * d);
                                f[0] += pull * dx / d;
                                f[1] += pull * dy / d;
                            }
                        }
                        *force = f;
                    }
                });
            }
        });
        for (p, f) in points.iter_mut().zip(&forces) {
            let (mut mx, mut my) = (f[0] * RATE, f[1] * RATE);
            let size = mx.hypot(my);
            if size > limit {
                mx *= limit / size;
                my *= limit / size;
            }
            p[0] += mx;
            p[1] += my;
        }
    }
    points
}

/// Barnes-Hut法で、離れた文書のまとまりを重心で代用する基準(まとまりの大きさ/距離)。
///
/// t-FDPの反発力は近距離でだけ強く、距離によって増減するため、重心で代用したときの誤差が
/// 大きくなりやすい。0.6では誤差が平均6%、最大35%になったため、平均1%程度になる値にした。
const THETA: f64 = 0.3;

/// t-FDPの反発力の大きさ(単位質量あたり)。γ=2。
fn t_force(d: f64) -> f64 {
    let s = 1.0 + d * d;
    d / (s * s)
}

/// Barnes-Hut法のための四分木。
struct Tree {
    cells: Vec<Cell>,
}

#[derive(Clone)]
struct Cell {
    x: f64,
    y: f64,
    size: f64,
    mass: f64,
    /// 座標の合計。構築後は重心に置き換える
    cx: f64,
    cy: f64,
    children: [u32; 4],
    divided: bool,
    /// 葉に入っている文書(1つだけの場合)
    point: u32,
}

const NONE: u32 = u32::MAX;

impl Tree {
    fn new(points: &[Point]) -> Self {
        let (mut x0, mut y0, mut x1, mut y1) = (
            f64::INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
        );
        for p in points {
            x0 = x0.min(p[0]);
            y0 = y0.min(p[1]);
            x1 = x1.max(p[0]);
            y1 = y1.max(p[1]);
        }
        let size = (x1 - x0).max(y1 - y0).max(1e-9) * 1.000_001;
        let mut tree = Self {
            cells: vec![Cell::empty(x0, y0, size)],
        };
        for (i, &p) in points.iter().enumerate() {
            tree.insert(i, p, points);
        }
        for cell in &mut tree.cells {
            if cell.mass > 0.0 {
                cell.cx /= cell.mass;
                cell.cy /= cell.mass;
            }
        }
        tree
    }

    fn insert(&mut self, i: usize, p: Point, points: &[Point]) {
        let mut c = 0;
        loop {
            let cell = &mut self.cells[c];
            cell.mass += 1.0;
            cell.cx += p[0];
            cell.cy += p[1];
            if !cell.divided {
                if cell.mass == 1.0 {
                    cell.point = i as u32;
                    return;
                }
                if cell.size < 1e-9 {
                    // ほぼ同じ座標の文書は、分けずに同じ葉に入れる
                    cell.point = NONE;
                    return;
                }
                let old = std::mem::replace(&mut cell.point, NONE);
                cell.divided = true;
                if old != NONE {
                    let q = points[old as usize];
                    let child = self.child(c, q);
                    let leaf = &mut self.cells[child];
                    leaf.mass = 1.0;
                    leaf.cx = q[0];
                    leaf.cy = q[1];
                    leaf.point = old;
                }
            }
            c = self.child(c, p);
        }
    }

    fn child(&mut self, c: usize, p: Point) -> usize {
        let cell = &self.cells[c];
        let half = cell.size / 2.0;
        let right = p[0] >= cell.x + half;
        let lower = p[1] >= cell.y + half;
        let q = usize::from(right) + 2 * usize::from(lower);
        if cell.children[q] == NONE {
            let (x, y) = (
                cell.x + if right { half } else { 0.0 },
                cell.y + if lower { half } else { 0.0 },
            );
            self.cells.push(Cell::empty(x, y, half));
            let index = (self.cells.len() - 1) as u32;
            self.cells[c].children[q] = index;
        }
        self.cells[c].children[q] as usize
    }

    /// `p`にある文書が、ほかのすべての文書から受ける反発力。
    fn repulsion(&self, p: Point, theta: f64) -> Point {
        let mut force = [0.0, 0.0];
        let mut stack = vec![0usize];
        while let Some(c) = stack.pop() {
            let cell = &self.cells[c];
            if cell.mass == 0.0 {
                continue;
            }
            let (dx, dy) = (p[0] - cell.cx, p[1] - cell.cy);
            let d = dx.hypot(dy);
            if cell.divided && cell.size >= theta * d {
                stack.extend(
                    cell.children
                        .iter()
                        .filter(|&&k| k != NONE)
                        .map(|&k| k as usize),
                );
                continue;
            }
            // 自分自身や同じ座標の文書は d=0 で、力は0になる
            if d > 1e-12 {
                let push = cell.mass * t_force(d);
                force[0] += push * dx / d;
                force[1] += push * dy / d;
            }
        }
        force
    }
}

impl Cell {
    fn empty(x: f64, y: f64, size: f64) -> Self {
        Self {
            x,
            y,
            size,
            mass: 0.0,
            cx: 0.0,
            cy: 0.0,
            children: [NONE; 4],
            divided: false,
            point: NONE,
        }
    }
}

/// 縦横比を保ったまま、描画領域の中央に収める。
fn fit(points: &[Point]) -> Vec<Point> {
    let margin = RADIUS * 2.0;
    let (mut x0, mut y0, mut x1, mut y1) = (
        f64::INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
    );
    for p in points {
        x0 = x0.min(p[0]);
        y0 = y0.min(p[1]);
        x1 = x1.max(p[0]);
        y1 = y1.max(p[1]);
    }
    let (w, h) = ((x1 - x0).max(1e-9), (y1 - y0).max(1e-9));
    let scale = ((WIDTH - 2.0 * margin) / w).min((HEIGHT - 2.0 * margin) / h);
    let (ox, oy) = ((WIDTH - w * scale) / 2.0, (HEIGHT - h * scale) / 2.0);
    points
        .iter()
        .map(|p| [ox + (p[0] - x0) * scale, oy + (p[1] - y0) * scale])
        .collect()
}

/// 配置を評価する。
///
/// - `stress`: 正規化ストレス。全組について (s·‖xi−xj‖ − dij)² / dij² の平均。
///   dijは最短経路長、sは値が最小になる倍率(図の大きさの影響を除く)。0に近いほど
///   グラフ上の距離を保っている。
/// - `neighborhood`: 近傍の保存率(NP1)。文書ごとに、線で結ばれた文書の集合と、
///   配置上で近い順に同じ数だけ選んだ文書の集合のJaccard係数を求め、平均する。
///   1に近いほど、つながっている文書が近くに配置されている。
/// - `overlap`: 描画領域に収めたとき、半径`RADIUS`の円がほかの円と重なる文書の割合。
pub fn evaluate(graph: &[Vec<usize>], points: &[Point]) -> Metrics {
    let n = points.len();
    let threads = std::thread::available_parallelism()
        .map_or(1, |c| c.get())
        .clamp(1, n.max(1));
    let parts: Vec<(f64, f64, f64, f64, usize)> = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..threads)
            .map(|t| {
                scope.spawn(move || {
                    let (mut a, mut b, mut pairs, mut jaccard, mut counted) =
                        (0.0, 0.0, 0.0, 0.0, 0usize);
                    let (mut hop, mut queue) = (Vec::new(), Vec::new());
                    let mut near: Vec<(f64, usize)> = Vec::with_capacity(n);
                    for i in (t..n).step_by(threads) {
                        hops(graph, i, &mut hop, &mut queue);
                        for j in i + 1..n {
                            if hop[j] == u32::MAX {
                                continue;
                            }
                            let d = f64::from(hop[j]);
                            let x = distance(points[i], points[j]);
                            a += x / d;
                            b += x * x / (d * d);
                            pairs += 1.0;
                        }
                        let k = graph[i].len();
                        if k == 0 || k >= n {
                            continue;
                        }
                        near.clear();
                        near.extend(
                            (0..n)
                                .filter(|&j| j != i)
                                .map(|j| (distance(points[i], points[j]), j)),
                        );
                        near.select_nth_unstable_by(k - 1, |x, y| {
                            x.0.total_cmp(&y.0).then(x.1.cmp(&y.1))
                        });
                        let common = near[..k]
                            .iter()
                            .filter(|&&(_, j)| graph[i].contains(&j))
                            .count();
                        jaccard += common as f64 / (2 * k - common) as f64;
                        counted += 1;
                    }
                    (a, b, pairs, jaccard, counted)
                })
            })
            .collect();
        workers
            .into_iter()
            .map(|w| w.join().expect("評価の計算が異常終了しました"))
            .collect()
    });
    let (a, b, pairs, jaccard, counted) = parts.iter().fold((0.0, 0.0, 0.0, 0.0, 0), |s, p| {
        (s.0 + p.0, s.1 + p.1, s.2 + p.2, s.3 + p.3, s.4 + p.4)
    });
    // Σ(s·x/d − 1)² を s について最小化すると、pairs − a²/b になる
    let stress = (pairs > 0.0 && b > 0.0).then(|| ((pairs - a * a / b) / pairs).max(0.0));
    let neighborhood = (counted > 0).then(|| jaccard / counted as f64);
    Metrics {
        stress,
        neighborhood,
        overlap: overlap(points),
    }
}

/// 半径`RADIUS`の円がほかの円と重なる文書の割合。
fn overlap(points: &[Point]) -> f64 {
    if points.is_empty() {
        return 0.0;
    }
    let size = RADIUS * 2.0;
    let key = |p: Point| ((p[0] / size).floor() as i64, (p[1] / size).floor() as i64);
    let mut grid: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
    for (i, &p) in points.iter().enumerate() {
        grid.entry(key(p)).or_default().push(i);
    }
    let hit = points
        .iter()
        .enumerate()
        .filter(|&(i, &p)| {
            let (cx, cy) = key(p);
            (-1..=1).any(|dx| {
                (-1..=1).any(|dy| {
                    grid.get(&(cx + dx, cy + dy)).is_some_and(|cell| {
                        cell.iter()
                            .any(|&j| j != i && distance(p, points[j]) <= size)
                    })
                })
            })
        })
        .count();
    hit as f64 / points.len() as f64
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path(n: usize) -> Vec<Vec<usize>> {
        (0..n)
            .map(|i| {
                [i.checked_sub(1), (i + 1 < n).then_some(i + 1)]
                    .into_iter()
                    .flatten()
                    .collect()
            })
            .collect()
    }

    /// 横`w`×縦`h`の格子グラフ。
    fn grid(w: usize, h: usize) -> Vec<Vec<usize>> {
        let mut graph = vec![Vec::new(); w * h];
        for y in 0..h {
            for x in 0..w {
                let i = y * w + x;
                if x + 1 < w {
                    graph[i].push(i + 1);
                    graph[i + 1].push(i);
                }
                if y + 1 < h {
                    graph[i].push(i + w);
                    graph[i + w].push(i);
                }
            }
        }
        graph
    }

    #[test]
    fn ファイル名の数字の前までを分類にする() {
        let names: Vec<String> = [
            "it-life-hack-1.txt",
            "it-life-hack-22.txt",
            "smax_3.txt",
            "peachy-4",
        ]
        .map(String::from)
        .into();
        let (groups, group_names) = groups(&names);
        assert_eq!(group_names, ["it-life-hack", "peachy", "smax"]);
        assert_eq!(groups, [0, 0, 2, 1]);
    }

    #[test]
    fn データの分類は多い順に並べ上限を超えればその他にまとめる() {
        let categories: Vec<String> = ["b", "a", "", "b"].map(String::from).into();
        let (groups, group_names) = groups_by_category(&categories);
        assert_eq!(group_names, ["b", "a", "その他"]);
        assert_eq!(groups, [0, 1, 2, 0]);

        let categories: Vec<String> = (0..MAX_GROUPS + 3).map(|i| format!("c{i:02}")).collect();
        let (groups, group_names) = groups_by_category(&categories);
        assert_eq!(group_names.len(), MAX_GROUPS);
        assert_eq!(group_names.last().unwrap(), "その他");
        assert_eq!(groups.iter().filter(|&&g| g == MAX_GROUPS - 1).count(), 4);
        assert_eq!(groups_by_category(&[String::new()]).1, ["すべての文書"]);
    }

    #[test]
    fn 形式に合わない名前が多ければ分類しない() {
        let names: Vec<String> = ["a-1.txt", "b-2.txt", "メモ.txt"].map(String::from).into();
        assert_eq!(groups(&names).1, ["すべての文書"]);
    }

    #[test]
    fn 相互近傍グラフは全体がつながる() {
        let texts: Vec<String> = (0..30)
            .map(|i| {
                format!(
                    "共通{} 語{} 語{} 孤立{}",
                    i % 3,
                    i,
                    i + 1,
                    if i == 7 { "x" } else { "" }
                )
            })
            .chain(["何とも似ていない 文書".to_owned()])
            .collect();
        let index = Index::new(texts.iter().map(String::as_str));
        let names: Vec<String> = (0..texts.len()).map(|i| format!("d-{i}")).collect();
        let corpus = Corpus::build(&index, Labels { names: &names, categories: None });
        let mut distance = Vec::new();
        hops(&corpus.graph, 0, &mut distance, &mut Vec::new());
        assert!(distance.iter().all(|&d| d != u32::MAX));
        assert_eq!(corpus.edges.len(), corpus.mutual_edges + corpus.added_edges);
        assert!(corpus
            .graph
            .iter()
            .all(|row| row.len() <= NEIGHBORS * 2 + 1));
    }

    #[test]
    fn pivot_mdsは一本道を直線に並べる() {
        let graph = path(20);
        let points = pivot_mds(&Pivots::new(&graph, 5), graph.len());
        // 第1軸の値が、道の順に単調に増えるか減る
        let x: Vec<f64> = points.iter().map(|p| p[0]).collect();
        let up = x.windows(2).all(|w| w[0] < w[1]);
        let down = x.windows(2).all(|w| w[0] > w[1]);
        assert!(up || down, "{x:?}");
    }

    #[test]
    fn 正確な配置ならストレスは0で近傍の保存率は1() {
        let graph = path(5);
        let points: Vec<Point> = (0..5).map(|i| [i as f64 * 30.0, 0.0]).collect();
        let metrics = evaluate(&graph, &points);
        assert!(metrics.stress.unwrap() < 1e-12);
        // 端の文書は近い1文書が隣、中の文書は近い2文書が両隣になる
        assert!((metrics.neighborhood.unwrap() - 1.0).abs() < 1e-12);
        assert_eq!(metrics.overlap, 0.0);
    }

    #[test]
    fn 重なりは半径の2倍以内の文書を数える() {
        let points = [[0.0, 0.0], [5.0, 0.0], [100.0, 0.0]];
        assert!((overlap(&points) - 2.0 / 3.0).abs() < 1e-12);
    }

    #[test]
    fn スパースストレス法はストレスを下げる() {
        let graph = grid(12, 12);
        let pivots = Pivots::new(&graph, 10);
        let mut rng = Rng::new(3);
        let random: Vec<Point> = (0..graph.len())
            .map(|_| [f64::from(rng.next()), f64::from(rng.next())])
            .collect();
        let before = evaluate(&graph, &fit(&random)).stress.unwrap();
        let after = evaluate(&graph, &fit(&sparse_stress(&graph, &pivots, &random)))
            .stress
            .unwrap();
        assert!(after < 0.05 && after < before / 5.0, "{before} -> {after}");
    }

    #[test]
    fn barnes_hut法の反発力は正確な値に近い() {
        let mut rng = Rng::new(5);
        let points: Vec<Point> = (0..300)
            .map(|_| {
                [
                    f64::from(rng.next()) / 3000.0,
                    f64::from(rng.next()) / 3000.0,
                ]
            })
            .collect();
        let tree = Tree::new(&points);
        let (mut worst, mut total) = (0.0f64, 0.0);
        for &p in points.iter().take(50) {
            let mut exact = [0.0, 0.0];
            for &q in &points {
                let (dx, dy) = (p[0] - q[0], p[1] - q[1]);
                let d = dx.hypot(dy);
                if d > 1e-12 {
                    exact[0] += t_force(d) * dx / d;
                    exact[1] += t_force(d) * dy / d;
                }
            }
            let approx = tree.repulsion(p, THETA);
            let error =
                (approx[0] - exact[0]).hypot(approx[1] - exact[1]) / exact[0].hypot(exact[1]);
            worst = worst.max(error);
            total += error;
        }
        assert!(
            total / 50.0 < 0.02 && worst < 0.1,
            "平均{} 最大{worst}",
            total / 50.0
        );
    }

    #[test]
    fn t_fdpはつながった文書を近くに置く() {
        // 2つの格子を1本の線でつないだグラフ
        let mut graph = grid(6, 6);
        let offset = graph.len();
        for row in grid(6, 6) {
            graph.push(row.into_iter().map(|j| j + offset).collect());
        }
        graph[0].push(offset);
        graph[offset].push(0);
        let pivots = Pivots::new(&graph, 10);
        let initial = pivot_mds(&pivots, graph.len());
        let metrics = evaluate(&graph, &fit(&t_fdp(&graph, &initial)));
        assert!(metrics.neighborhood.unwrap() > 0.5, "{metrics:?}");
        assert!(metrics.stress.unwrap() < 0.2, "{metrics:?}");
    }
}
