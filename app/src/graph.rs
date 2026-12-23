//! 類似貢献度ベクトルから構成グラフを作る(KNN / MST / MST-hML)。

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::search::Vector;

/// 重みなし無向グラフの隣接リスト。
pub type Graph = Vec<Vec<usize>>;

/// グラフの種類(どの文書どうしを線で結ぶか)。推奨は`KNN`。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize, ToSchema)]
#[serde(rename_all = "UPPERCASE")]
pub enum GraphType {
    /// K最近傍法
    #[default]
    Knn,
    /// 最小全域木
    Mst,
    /// MST-hML法
    Hml,
    /// 相互K近傍＋最小全域木(論文にない追加の手法)
    Mknn,
}

impl GraphType {
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "KNN" => Some(Self::Knn),
            "MST" => Some(Self::Mst),
            "HML" => Some(Self::Hml),
            "MKNN" => Some(Self::Mknn),
            _ => None,
        }
    }
}

/// `vectors`はノルム1に正規化済みであること。`vocabulary`は単語IDの上限。
pub fn build(kind: GraphType, vectors: &[Vector], vocabulary: usize) -> Graph {
    let similarity = distances(vectors, vocabulary);
    match kind {
        GraphType::Knn => knn(&similarity),
        GraphType::Mst => mst(&similarity),
        GraphType::Hml => hml(vectors, vocabulary, &similarity),
        GraphType::Mknn => mutual_knn(&similarity),
    }
}

/// 全ノード間の距離(1 - コサイン類似度)を求める。
///
/// 同点の扱いがC版と変わらないよう、行`i`の単語順に1から引いていく。
pub(crate) fn distances(vectors: &[Vector], vocabulary: usize) -> Vec<Vec<f64>> {
    let mut inverted = vec![Vec::new(); vocabulary];
    for (i, vector) in vectors.iter().enumerate() {
        for &(term, weight) in vector {
            inverted[term as usize].push((i, weight));
        }
    }
    vectors
        .iter()
        .map(|vector| {
            let mut row = vec![1.0; vectors.len()];
            for &(term, weight) in vector {
                for &(k, other) in &inverted[term as usize] {
                    row[k] -= weight * other;
                }
            }
            row
        })
        .collect()
}

/// K最近傍法。各ノードに近い順でエッジを加え、全体が連結になった時点で止める。
fn knn(distance: &[Vec<f64>]) -> Graph {
    let n = distance.len();
    let mut graph: Graph = vec![Vec::new(); n];
    let mut linked = vec![vec![false; n]; n];
    let mut used = vec![vec![false; n]; n];
    let mut selected = vec![0; n];
    for (i, row) in used.iter_mut().enumerate() {
        row[i] = true;
    }

    for round in 0..n {
        for i in 0..n {
            if selected[i] > round {
                continue;
            }
            let min = (0..n)
                .filter(|&j| !used[i][j])
                .map(|j| distance[i][j])
                .fold(f64::INFINITY, f64::min);
            // 同じ距離のノードはまとめて隣接させる
            for j in 0..n {
                if used[i][j] || distance[i][j] > min {
                    continue;
                }
                if !linked[i][j] {
                    graph[i].push(j);
                    linked[i][j] = true;
                }
                if !linked[j][i] {
                    graph[j].push(i);
                    linked[j][i] = true;
                }
                used[i][j] = true;
                selected[i] += 1;
            }
        }
        if is_connected(&graph) {
            break;
        }
    }
    graph
}

fn is_connected(graph: &Graph) -> bool {
    path_lengths(graph, 0).iter().all(Option::is_some)
}

/// `start`から各ノードまでの最短経路長を幅優先探索で求める。
pub fn path_lengths(graph: &Graph, start: usize) -> Vec<Option<u32>> {
    let mut length = vec![None; graph.len()];
    if graph.is_empty() {
        return length;
    }
    length[start] = Some(0);
    let mut queue = std::collections::VecDeque::from([(start, 0)]);
    while let Some((i, d)) = queue.pop_front() {
        for &j in &graph[i] {
            if length[j].is_none() {
                length[j] = Some(d + 1);
                queue.push_back((j, d + 1));
            }
        }
    }
    length
}

/// 最小全域木(プリム法)。
fn mst(distance: &[Vec<f64>]) -> Graph {
    let n = distance.len();
    let mut graph: Graph = vec![Vec::new(); n];
    if n == 0 {
        return graph;
    }
    let mut best = distance[0].clone();
    let mut parent = vec![0; n];
    let mut in_tree = vec![false; n];
    in_tree[0] = true;

    for _ in 1..n {
        let mut next = None;
        let mut min = f64::INFINITY;
        for j in 0..n {
            if !in_tree[j] && best[j] < min {
                min = best[j];
                next = Some(j);
            }
        }
        let Some(k) = next else { break };
        in_tree[k] = true;
        graph[parent[k]].push(k);
        graph[k].push(parent[k]);
        for j in 0..n {
            if !in_tree[j] && distance[k][j] < best[j] {
                best[j] = distance[k][j];
                parent[j] = k;
            }
        }
    }
    graph
}

/// 相互K近傍で選ぶ近傍の数。100件・60クエリで、10では線の数がK最近傍法と同程度になり、
/// 5の方がKKでのcvが小さかった。
pub const MUTUAL_K: usize = 5;

/// 相互K近傍グラフに最小全域木を重ねる。
///
/// 互いに近い順で上位`MUTUAL_K`件に入る組だけを結ぶと、似ている文書のまとまりが分かれて
/// 見える一方、全体がつながらないことがある。そこで最小全域木の辺を加えて連結にする。
/// 近さが同じ場合は番号の小さいノードを先に選ぶ。
fn mutual_knn(distance: &[Vec<f64>]) -> Graph {
    let n = distance.len();
    let nearest: Vec<Vec<usize>> = (0..n)
        .map(|i| {
            let mut order: Vec<usize> = (0..n).filter(|&j| j != i).collect();
            order.sort_by(|&a, &b| distance[i][a].total_cmp(&distance[i][b]));
            order.truncate(MUTUAL_K);
            order
        })
        .collect();
    let mut graph = mst(distance);
    for i in 0..n {
        for &j in &nearest[i] {
            if j > i && nearest[j].contains(&i) && !graph[i].contains(&j) {
                graph[i].push(j);
                graph[j].push(i);
            }
        }
    }
    graph
}

/// MST-hML。最小全域木に含まれない組のうち、類似度が高い順にノード数-1本を加える。
///
/// C版は最小全域木に含まれる組の分だけ未初期化の要素を並べ替えに混ぜていた。
/// ここでは候補に入れない。
fn hml(vectors: &[Vector], vocabulary: usize, distance: &[Vec<f64>]) -> Graph {
    let n = vectors.len();
    let mut graph = mst(distance);
    let mut weights = vec![0.0; vocabulary];
    let mut candidates = Vec::new();
    for i in 0..n {
        for &(term, weight) in &vectors[i] {
            weights[term as usize] = weight;
        }
        for (j, other) in vectors.iter().enumerate().skip(i + 1) {
            if graph[i].contains(&j) {
                continue;
            }
            let similarity = other
                .iter()
                .fold(0.0, |sum, &(term, weight)| sum + weights[term as usize] * weight);
            candidates.push((similarity, i, j));
        }
        for &(term, _) in &vectors[i] {
            weights[term as usize] = 0.0;
        }
    }
    // 安定ソートなので、同点は(i, j)の昇順のまま残る
    candidates.sort_by(|a, b| b.0.total_cmp(&a.0));
    for &(_, i, j) in candidates.iter().take(n.saturating_sub(1)) {
        graph[i].push(j);
        graph[j].push(i);
    }
    graph
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 相互k近傍グラフは最小全域木を含み全体がつながる() {
        // 直線上に並ぶ点。両端の塊は互いに近傍に入らない
        let x: [f64; 12] = [0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 50.0, 51.0, 52.0, 53.0, 54.0, 55.0];
        let distance: Vec<Vec<f64>> =
            x.iter().map(|a| x.iter().map(|b| (a - b).abs()).collect()).collect();
        let graph = mutual_knn(&distance);
        assert!(is_connected(&graph));
        let tree = mst(&distance);
        for (i, row) in tree.iter().enumerate() {
            assert!(row.iter().all(|j| graph[i].contains(j)), "最小全域木の辺を含む");
        }
        // 塊どうしをつなぐ線は、最小全域木の1本(5番と6番)だけ
        let bridges: usize = (0..6).map(|i| graph[i].iter().filter(|&&j| j >= 6).count()).sum();
        assert_eq!(bridges, 1);
        assert!(graph[5].contains(&6));
        // 相互近傍の線は対称に入り、重複しない
        for (i, row) in graph.iter().enumerate() {
            assert!(row.iter().all(|&j| graph[j].contains(&i)));
            let mut sorted = row.clone();
            sorted.sort_unstable();
            sorted.dedup();
            assert_eq!(sorted.len(), row.len());
        }
        assert!(graph.iter().map(Vec::len).sum::<usize>() / 2 > tree.len() - 1);
    }
}
