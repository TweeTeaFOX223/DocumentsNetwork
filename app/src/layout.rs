//! 構成グラフのノードを2次元平面に配置する(SE / MDS / CE / KKと、論文にない追加のKKCE / SGD / TFDP)。
//!
//! MDS・CE・KKの計算式と計算順序は、元のC版(mds.c / ce.c / kk.c)に合わせている。

use std::cmp::Reverse;
use std::collections::BinaryHeap;

use nalgebra::{DMatrix, SymmetricEigen};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::graph::{path_lengths, Graph};
use crate::overview::{self, MapLayout};
use crate::rng::Rng;

pub const WIDTH: f64 = 1600.0;
pub const HEIGHT: f64 = 700.0;
/// 画面で表示するノードの半径。クエリ文書と、それ以外の文書。`on`の計算にも使う
pub const QUERY_RADIUS: u32 = 12;
pub const RADIUS: u32 = 6;

/// 反復の上限。C版と同じ値。
const MAX_UPDATES: usize = 10_000_000;
/// 勾配の2乗ノルムがこの値を下回ったら収束とみなす。
const CONVERGED: f64 = 1.0e-4;
/// コレスキー分解で正定値とみなす下限。
const MIN_PIVOT: f64 = 1.0e-4;
/// 前の図に続けて描くために必要な、共通するノードの数
const MIN_SHARED: usize = 3;
/// 似ているほど線を短くするときに、類似度を線の長さに反映する強さ。0なら、すべての線が同じ長さになる
const SIMILARITY_STRENGTH: f64 = 0.5;

pub type Point = [f64; 2];

/// すべてのノードの組の、目標の距離。ばねの自然長に使う
pub type Lengths = Vec<Vec<f64>>;

/// 配置方法。推奨は`KK`。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize, ToSchema)]
#[serde(rename_all = "UPPERCASE")]
pub enum LayoutType {
    /// スペクトラル法
    Se,
    /// 多次元尺度法
    Mds,
    /// クロスエントロピー法
    Ce,
    /// ばねモデル法
    #[default]
    Kk,
    /// ばねモデル法にクロスエントロピー法を混ぜた方法(論文にない追加の手法)
    Kkce,
    /// ストレス最小化法。全組のストレスを確率的勾配降下法で小さくする(論文にない追加の手法)
    Sgd,
    /// t-FDP。線で結ばれたノードを引き寄せ、全組を裾の重い関数で反発させる(論文にない追加の手法)
    Tfdp,
}

/// 計算した配置を、描画領域に収める方法。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Fit {
    /// 縦と横を別々の倍率で、描画領域いっぱいに広げる(論文の方法)
    #[default]
    Stretch,
    /// 最も大きく描ける角度に回し、縦と横を同じ倍率で広げる(論文にない追加の処理)
    KeepAspect,
    /// 回さずに、縦と横を同じ倍率で広げる。前の図に続けて描くときに使う
    KeepAngle,
}

impl Fit {
    pub fn new(keep_aspect: bool) -> Self {
        if keep_aspect { Self::KeepAspect } else { Self::Stretch }
    }

    pub(crate) fn apply(self, points: Vec<Point>) -> Vec<Point> {
        match self {
            Self::Stretch => stretch(points),
            Self::KeepAspect => scale_evenly(points, 180),
            Self::KeepAngle => scale_evenly(points, 1),
        }
    }
}

/// 配置の計算と、計算した後の処理の選び方。既定は論文の方法。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Style {
    pub fit: Fit,
    /// 似た条件の図が似た形になるようにする(論文にない追加の処理)。
    /// KKとKKCEは、乱数の代わりに多次元尺度法の配置から計算を始める。どの配置方法でも、最後に向きをそろえる
    pub stable: bool,
    /// ノードの重なりを取り除く(論文にない追加の処理)
    pub remove_overlaps: bool,
    /// 似ている文書を結ぶ線ほど短くする(論文にない追加の処理)。KKとKKCEだけで使う
    pub weighted_edges: bool,
}

impl LayoutType {
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "SE" => Some(Self::Se),
            "MDS" => Some(Self::Mds),
            "CE" => Some(Self::Ce),
            "KK" => Some(Self::Kk),
            "KKCE" => Some(Self::Kkce),
            "SGD" => Some(Self::Sgd),
            "TFDP" => Some(Self::Tfdp),
            _ => None,
        }
    }

    /// C版で、実行のたびに初期配置が変わる手法かどうか。
    pub fn is_randomized(self) -> bool {
        matches!(self, Self::Ce | Self::Kk | Self::Kkce)
    }

    /// 線の目標の長さを決められる手法かどうか。
    pub fn has_lengths(self) -> bool {
        matches!(self, Self::Kk | Self::Kkce)
    }
}

/// 似ている文書を結ぶ線ほど短くなるように、すべてのノードの組の目標の距離を決める
/// (論文にない追加の処理)。
///
/// 線の長さは、`distance`(1 - 類似度)を、グラフのすべての線の平均で割った値に応じて決める。
/// 線で結ばれていない組の距離は、線の長さの合計が最も小さい道の長さとする。
pub fn weighted_lengths(graph: &Graph, distance: impl Fn(usize, usize) -> f64) -> Lengths {
    // 丸め誤差で、類似度が1をわずかに超えることがある
    let far: Vec<Vec<f64>> =
        graph.iter().enumerate().map(|(i, row)| row.iter().map(|&j| distance(i, j).max(0.0)).collect()).collect();
    let mean = far.iter().flatten().sum::<f64>() / far.iter().flatten().count() as f64;
    let length = |d: f64| 1.0 + SIMILARITY_STRENGTH * (d / mean.max(1.0e-9) - 1.0);
    (0..graph.len())
        .map(|start| {
            // ダイクストラ法。0以上の実数は、ビット列の大小と値の大小が一致する
            let mut total = vec![f64::INFINITY; graph.len()];
            total[start] = 0.0;
            let mut heap = BinaryHeap::from([Reverse((0.0f64.to_bits(), start))]);
            while let Some(Reverse((bits, i))) = heap.pop() {
                let base = f64::from_bits(bits);
                if base > total[i] {
                    continue;
                }
                for (&j, &d) in graph[i].iter().zip(&far[i]) {
                    let next = base + length(d);
                    if next < total[j] {
                        total[j] = next;
                        heap.push(Reverse((next.to_bits(), j)));
                    }
                }
            }
            total
        })
        .collect()
}

/// `style`に従ってグラフを配置する。ノードは検索結果の順位の順に並んでいること。
///
/// `lengths`は、KKとKKCEで使う、ノードの組ごとの目標の距離。`None`なら、論文の方法と同じく、
/// 間にある線の本数とする。
///
/// `previous`は、前の図での各ノードの位置。`style.stable`のときだけ使い、前の図と同じ文書が
/// 近い位置に残るようにする。前の図がなければ空にする。
pub fn arrange(
    kind: LayoutType,
    graph: &Graph,
    lengths: Option<&Lengths>,
    style: Style,
    previous: &[Option<Point>],
    seed: u32,
) -> Vec<Point> {
    let Style { fit, stable, remove_overlaps: remove, weighted_edges: _ } = style;
    let follows = stable && previous.iter().flatten().count() >= MIN_SHARED;
    if follows {
        if let Some(mut points) = follow(kind, graph, lengths, fit, previous, seed) {
            orient_to(&mut points, previous);
            return points;
        }
    }
    let mut points = if stable {
        place_from_mds(kind, graph, lengths, fit, seed)
    } else {
        place(kind, graph, lengths, fit, seed)
    };
    if remove {
        points = remove_overlaps(points, fit);
    }
    if follows {
        orient_to(&mut points, previous);
    } else if stable {
        orient(&mut points);
    }
    points
}

/// KKとKKCEを、前の図の位置から計算する。ほかの配置方法と、計算できなかった場合は`None`。
fn follow(
    kind: LayoutType,
    graph: &Graph,
    lengths: Option<&Lengths>,
    fit: Fit,
    previous: &[Option<Point>],
    seed: u32,
) -> Option<Vec<Point>> {
    if !kind.has_lengths() {
        return None;
    }
    let spring = Spring::new(graph, lengths);
    let mut points = spring_from(&spring, fill(graph, previous), &mut Rng::new(seed))?;
    if kind == LayoutType::Kkce {
        points = mix(graph, &spring, points);
    }
    if !points.iter().flatten().all(|v| v.is_finite()) {
        return None;
    }
    // 最も大きく描ける角度に回すと位置が変わるため、前の図の角度のまま収める。
    // その分だけ小さくなって重なりが増えるので、取り除く
    let fit = if fit == Fit::KeepAspect { Fit::KeepAngle } else { fit };
    Some(remove_overlaps(fit.apply(turn_to(points, previous)), fit))
}

/// 前の図にないノードを、線で結ばれたノードの真ん中に置く。
fn fill(graph: &Graph, previous: &[Option<Point>]) -> Vec<Point> {
    let mut points = previous.to_vec();
    loop {
        let added: Vec<(usize, Point)> = (0..points.len())
            .filter(|&i| points[i].is_none())
            .filter_map(|i| {
                let near: Vec<Point> = graph[i].iter().filter_map(|&j| points[j]).collect();
                let mean = |axis: usize| near.iter().map(|p| p[axis]).sum::<f64>() / near.len() as f64;
                (!near.is_empty()).then(|| (i, [mean(0), mean(1)]))
            })
            .collect();
        if added.is_empty() {
            break;
        }
        for (i, point) in added {
            points[i] = Some(point);
        }
    }
    points.into_iter().map(|p| p.unwrap_or([WIDTH / 2.0, HEIGHT / 2.0])).collect()
}

/// 前の図にもあるノードの位置が最もよく合う角度に回す。
fn turn_to(points: Vec<Point>, previous: &[Option<Point>]) -> Vec<Point> {
    let pairs: Vec<(Point, Point)> = points.iter().zip(previous).filter_map(|(&p, old)| Some((p, (*old)?))).collect();
    let mean = |of: fn(&(Point, Point)) -> Point, axis: usize| {
        pairs.iter().map(|pair| of(pair)[axis]).sum::<f64>() / pairs.len() as f64
    };
    let new = [mean(|p| p.0, 0), mean(|p| p.0, 1)];
    let old = [mean(|p| p.1, 0), mean(|p| p.1, 1)];
    let (mut along, mut across) = (0.0, 0.0);
    for (p, q) in &pairs {
        let (a, b) = ([p[0] - new[0], p[1] - new[1]], [q[0] - old[0], q[1] - old[1]]);
        along += a[0] * b[0] + a[1] * b[1];
        across += a[0] * b[1] - a[1] * b[0];
    }
    let (sin, cos) = across.atan2(along).sin_cos();
    points.iter().map(|p| [cos * p[0] - sin * p[1], sin * p[0] + cos * p[1]]).collect()
}

/// KKとKKCEを、多次元尺度法の配置から計算する。ほかの配置方法と、計算できなかった場合は[`place`]と同じ。
fn place_from_mds(
    kind: LayoutType,
    graph: &Graph,
    lengths: Option<&Lengths>,
    fit: Fit,
    seed: u32,
) -> Vec<Point> {
    if kind.has_lengths() {
        let spring = Spring::new(graph, lengths);
        let mut rng = Rng::new(seed);
        for _ in 0..10 {
            let points = mds(graph, &mut rng)
                .and_then(|p| spring_from(&spring, p, &mut rng))
                .map(|p| if kind == LayoutType::Kkce { mix(graph, &spring, p) } else { p });
            if let Some(points) = points.filter(|p| p.iter().flatten().all(|v| v.is_finite())) {
                return fit.apply(points);
            }
        }
    }
    place(kind, graph, lengths, fit, seed)
}

/// `points`の配置から始める、ばねモデル法。
fn spring_from(spring: &Spring, mut points: Vec<Point>, rng: &mut Rng) -> Option<Vec<Point>> {
    /// 同じ座標のノードを離すための、初期配置のずれの幅
    const JITTER: f64 = 0.05;
    // ばねモデル法の目的関数が最小になる倍率に、大きさを合わせる
    let (mut linear, mut square) = (0.0, 0.0);
    for i in 0..points.len() {
        for j in i + 1..points.len() {
            let ratio = difference(points[i], points[j]).1.sqrt() / spring.length[i][j];
            linear += ratio;
            square += ratio * ratio;
        }
    }
    let scale = linear / square;
    for value in points.iter_mut().flatten() {
        *value = *value * scale + (f64::from(rng.next() % 1000) / 1000.0 - 0.5) * JITTER;
    }
    descend_from(spring, points, rng)
}

/// 左右と上下を必要に応じて反転し、順位の高い文書が左上に寄る向きにそろえる。
///
/// 配置の計算では、裏返した図も同じ良さになり、どちらになるかは決まらない。
fn orient(points: &mut [Point]) {
    let middle = (points.len() as f64 - 1.0) / 2.0;
    for (axis, size) in [WIDTH, HEIGHT].into_iter().enumerate() {
        let lean: f64 = points.iter().enumerate().map(|(rank, p)| (middle - rank as f64) * p[axis]).sum();
        if lean > 0.0 {
            flip(points, axis, size);
        }
    }
}

/// 左右と上下を、前の図からの移動が小さくなる場合に反転する。
fn orient_to(points: &mut [Point], previous: &[Option<Point>]) {
    for (axis, size) in [WIDTH, HEIGHT].into_iter().enumerate() {
        let pairs: Vec<(f64, f64)> =
            points.iter().zip(previous).filter_map(|(p, old)| Some((p[axis], (*old)?[axis]))).collect();
        let moved = |of: &dyn Fn(f64) -> f64| pairs.iter().map(|&(new, old)| (of(new) - old).powi(2)).sum::<f64>();
        if moved(&|new| size - new) < moved(&|new| new) {
            flip(points, axis, size);
        }
    }
}

fn flip(points: &mut [Point], axis: usize, size: f64) {
    for p in points {
        p[axis] = ((size - p[axis]) * 1e6).round() / 1e6;
    }
}

/// グラフを配置し、描画領域に収まる座標を返す。`graph`は連結であること。
pub fn place(
    kind: LayoutType,
    graph: &Graph,
    lengths: Option<&Lengths>,
    fit: Fit,
    seed: u32,
) -> Vec<Point> {
    let spring = Spring::new(graph, lengths);
    // ノードが偶然重なると勾配が発散するため、その場合は続きの乱数で配置し直す
    let mut rng = Rng::new(seed);
    for _ in 0..10 {
        let points = match kind {
            LayoutType::Se => spectral(graph),
            LayoutType::Mds => mds(graph, &mut rng),
            LayoutType::Ce => descend(&CrossEntropy::new(graph), &mut rng),
            LayoutType::Kk => descend(&spring, &mut rng),
            LayoutType::Kkce => descend(&spring, &mut rng).map(|p| mix(graph, &spring, p)),
            LayoutType::Sgd => steady(graph, MapLayout::SparseStress),
            LayoutType::Tfdp => steady(graph, MapLayout::TFdp),
        };
        if let Some(points) = points.filter(|p| p.iter().flatten().all(|v| v.is_finite())) {
            return fit.apply(points);
        }
    }
    fit.apply(circle(graph.len()))
}

/// 乱数を使わず、多次元尺度法の配置から計算する手法。
fn steady(graph: &Graph, kind: MapLayout) -> Option<Vec<Point>> {
    // 2点以下では、始めに使う多次元尺度法の配置を計算できない
    if graph.len() < 3 {
        return Some((0..graph.len()).map(|i| [i as f64, 0.0]).collect());
    }
    Some(overview::draw(graph, kind))
}

/// 検索結果の`rank`番目(0はクエリ文書)のノードの半径。
pub fn radius(rank: usize) -> u32 {
    if rank == 0 { QUERY_RADIUS } else { RADIUS }
}

/// 重なっているノードの組の数(論文の評価項目`on`)。中心間の距離が半径の和以下なら重なりとする。
pub fn overlaps(points: &[Point]) -> usize {
    let mut count = 0;
    for i in 0..points.len() {
        for j in i + 1..points.len() {
            let (_, squared) = difference(points[i], points[j]);
            let limit = f64::from(radius(i) + radius(j));
            if squared <= limit * limit {
                count += 1;
            }
        }
    }
    count
}

/// 配置後に、ノードの重なりを取り除く(論文にない追加の処理)。
///
/// PRISM(Gansner, Hu 2010)の考え方で、重なっている組には重ならない距離を、それ以外の組には
/// 今の距離を目標にしたストレスを小さくし、元の配置の位置関係をできるだけ保ったまま広げる。
/// ノード数が少ないため、PRISMの近接グラフの代わりに全組を使う。描画領域に収め直すと
/// 縮んで再び重なることがあるため、重なりがなくなるまで繰り返す。
pub fn remove_overlaps(points: Vec<Point>, fit: Fit) -> Vec<Point> {
    const ROUNDS: usize = 30;
    const EPOCHS: usize = 15;
    /// 重なりを解くときの、半径の和に対する余裕
    const MARGIN: f64 = 1.15;
    let n = points.len();
    let mut points = points;
    let mut best = (overlaps(&points), points.clone());
    let mut rng = Rng::new(1);
    for _ in 0..ROUNDS {
        if best.0 == 0 {
            break;
        }
        let mut terms = Vec::with_capacity(n * n.saturating_sub(1) / 2);
        for i in 0..n {
            for j in i + 1..n {
                let (_, squared) = difference(points[i], points[j]);
                let current = squared.sqrt();
                let need = f64::from(radius(i) + radius(j)) * MARGIN;
                terms.push((i, j, current.max(need)));
            }
        }
        // 同じ座標のノードは離す方向が決まらないため、少しずらす
        for p in &mut points {
            p[0] += (f64::from(rng.next() % 1000) / 1000.0 - 0.5) * 1e-3;
            p[1] += (f64::from(rng.next() % 1000) / 1000.0 - 0.5) * 1e-3;
        }
        let w_min = terms.iter().map(|t| 1.0 / (t.2 * t.2)).fold(f64::INFINITY, f64::min);
        let w_max = terms.iter().map(|t| 1.0 / (t.2 * t.2)).fold(0.0, f64::max);
        let (eta_max, eta_min) = (1.0 / w_min, 0.1 / w_max);
        let decay = (eta_max / eta_min).ln() / (EPOCHS - 1) as f64;
        for epoch in 0..EPOCHS {
            let eta = eta_max * (-decay * epoch as f64).exp();
            for k in (1..terms.len()).rev() {
                let r = ((rng.next() << 15) | rng.next()) as usize % (k + 1);
                terms.swap(k, r);
            }
            for &(i, j, target) in &terms {
                let (d, squared) = difference(points[i], points[j]);
                let length = squared.sqrt();
                if length < 1e-12 {
                    continue;
                }
                let mu = (eta / (target * target)).min(1.0);
                let shift = mu * (length - target) / length / 2.0;
                for h in 0..2 {
                    points[i][h] -= shift * d[h];
                    points[j][h] += shift * d[h];
                }
            }
        }
        points = fit.apply(points);
        let count = overlaps(&points);
        if count < best.0 {
            best = (count, points.clone());
        }
    }
    best.1
}

/// 配置を計算できなかった場合の代替。
fn circle(n: usize) -> Vec<Point> {
    (0..n)
        .map(|i| {
            let angle = std::f64::consts::TAU * i as f64 / n as f64;
            [angle.cos(), angle.sin()]
        })
        .collect()
}

/// 上下左右に1%の余白を残して描画領域いっぱいに広げ、小数点以下6桁に丸める。
fn stretch(mut points: Vec<Point>) -> Vec<Point> {
    for (axis, size) in [WIDTH, HEIGHT].into_iter().enumerate() {
        let min = points.iter().map(|p| p[axis]).fold(f64::INFINITY, f64::min);
        let max = points.iter().map(|p| p[axis]).fold(f64::NEG_INFINITY, f64::max);
        let range = max - min;
        for p in &mut points {
            let ratio = if range > 0.0 { (p[axis] - min) / range } else { 0.5 };
            p[axis] = ((0.98 * size * ratio + 0.01 * size) * 1e6).round() / 1e6;
        }
    }
    points
}

/// 0度から`limit`度未満のうち最も大きく描ける角度に回し、縦と横を同じ倍率で広げて、描画領域の中央に置く。
/// 余白と丸め方は[`stretch`]に合わせる。
fn scale_evenly(points: Vec<Point>, limit: u32) -> Vec<Point> {
    let size = [WIDTH, HEIGHT];
    let mut best = (0.0, points.clone(), [0.0; 2]);
    // 180度回すと、上下左右が入れ替わるだけで大きさは変わらない
    for degree in (0..limit).step_by(2) {
        let (sin, cos) = f64::from(degree).to_radians().sin_cos();
        let turned: Vec<Point> =
            points.iter().map(|p| [cos * p[0] - sin * p[1], sin * p[0] + cos * p[1]]).collect();
        let range = [0, 1].map(|axis| {
            let values = turned.iter().map(|p| p[axis]);
            (values.clone().fold(f64::INFINITY, f64::min), values.fold(f64::NEG_INFINITY, f64::max))
        });
        let scale = (0..2)
            .map(|axis| 0.98 * size[axis] / (range[axis].1 - range[axis].0))
            .fold(f64::INFINITY, f64::min);
        if scale.is_finite() && scale > best.0 {
            best = (scale, turned, range.map(|(min, max)| (min + max) / 2.0));
        }
    }
    let (scale, mut points, center) = best;
    for p in &mut points {
        for axis in 0..2 {
            let value = size[axis] / 2.0 + scale * (p[axis] - center[axis]);
            p[axis] = (value * 1e6).round() / 1e6;
        }
    }
    points
}

fn to_points(axes: [Vec<f64>; 2]) -> Vec<Point> {
    let [x, y] = axes;
    x.into_iter().zip(y).map(|(x, y)| [x, y]).collect()
}

fn dot(a: &[f64], b: &[f64]) -> f64 {
    a.iter().zip(b).fold(0.0, |sum, (x, y)| sum + x * y)
}

fn subtract_mean(v: &mut [f64]) {
    let mean = v.iter().fold(0.0, |sum, x| sum + x) / v.len() as f64;
    v.iter_mut().for_each(|x| *x -= mean);
}

/// スペクトラル法。
///
/// ノルム1の制約のもとで、隣接ノード間の座標の差の2乗和を最小化する。解は、グラフ
/// ラプラシアンの固有値を小さい順に並べたときの2番目と3番目の固有ベクトルになる
/// (1番目は全ノードが同じ座標になる自明な解)。
///
/// C版(se.c)は反復式で座標を掛け忘れており、この最小解に収束していなかった。
fn spectral(graph: &Graph) -> Option<Vec<Point>> {
    let n = graph.len();
    if n < 3 {
        return Some((0..n).map(|i| [i as f64, 0.0]).collect());
    }
    let mut laplacian = DMatrix::zeros(n, n);
    for (i, row) in graph.iter().enumerate() {
        laplacian[(i, i)] = row.len() as f64;
        for &j in row {
            laplacian[(i, j)] = -1.0;
        }
    }
    let eigen = SymmetricEigen::new(laplacian);
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by(|&a, &b| eigen.eigenvalues[a].total_cmp(&eigen.eigenvalues[b]));
    let axis = |rank: usize| {
        let vector = eigen.eigenvectors.column(order[rank]);
        // 固有ベクトルの符号は任意なので、絶対値が最大の成分を正にして左右の向きを固定する
        let sign = vector[vector.icamax()].signum();
        vector.iter().map(|v| v * sign).collect()
    };
    Some(to_points([axis(1), axis(2)]))
}

/// 多次元尺度法。
fn mds(graph: &Graph, rng: &mut Rng) -> Option<Vec<Point>> {
    let n = graph.len();
    let normalize = |v: &mut [f64]| {
        let scale = (1.0 / dot(v, v)).sqrt();
        v.iter_mut().for_each(|x| *x *= scale);
    };
    let mut distance: Vec<Vec<f64>> = (0..n)
        .map(|i| path_lengths(graph, i).into_iter().map(|d| d.map_or(-1.0, f64::from)).collect())
        .collect();
    // 行、列の順に平均を引く(二重中心化)
    for row in &mut distance {
        subtract_mean(row);
    }
    for j in 0..n {
        let mean = distance.iter().fold(0.0, |sum, row| sum + row[j]) / n as f64;
        distance.iter_mut().for_each(|row| row[j] -= mean);
    }

    let mut axes: [Vec<f64>; 2] = Default::default();
    for axis in &mut axes {
        *axis = (0..n)
            .map(|_| {
                let value = f64::from(rng.next() % 10000) / 10000.0;
                if rng.next().is_multiple_of(2) { -value } else { value }
            })
            .collect();
        normalize(axis);
    }

    for k in 0..2 {
        for _ in 0..100 {
            let mut next: Vec<f64> = distance
                .iter()
                .map(|row| row.iter().zip(&axes[k]).fold(0.0, |sum, (d, w)| sum - d * w))
                .collect();
            normalize(&mut next);
            let error = next
                .iter()
                .zip(&axes[k])
                .map(|(new, old)| (old - new).abs())
                .fold(0.0, f64::max);
            if k == 1 {
                let overlap = dot(&next, &axes[0]);
                for (value, first) in next.iter_mut().zip(&axes[0]) {
                    *value -= overlap * first;
                }
            }
            normalize(&mut next);
            axes[k] = next;
            if error < 1.0e-8 {
                break;
            }
        }
    }
    Some(to_points(axes))
}

/// 1ノードずつ動かして目的関数を下げる手法(CE / KK)で共通の計算。
trait Energy {
    fn len(&self) -> usize;
    /// ノード対の目的関数の値と、勾配に掛ける係数。`squared`は座標間の距離の2乗。
    fn pair(&self, i: usize, j: usize, squared: f64) -> (f64, f64);
    /// ノード対のヘッセ行列への寄与。(対角成分, 座標差の積に掛ける係数)を返す。
    fn curvature(&self, i: usize, j: usize, squared: f64) -> (f64, f64);
    /// ニュートン法の更新を採用できなかった場合の移動量。`None`なら収束不能。
    fn fallback(&self, step: &Step, rng: &mut Rng) -> Point;
}

/// 更新を採用できなかったときに、代わりの移動量を決めるための情報。
struct Step<'a> {
    gradient: Point,
    /// 下三角だけを使うヘッセ行列
    hessian: [Point; 2],
    /// 対角成分への寄与の絶対値の合計
    diagonal: f64,
    /// 移動量を採用できるかどうか
    accept: &'a dyn Fn(Point) -> bool,
}

fn difference(a: Point, b: Point) -> (Point, f64) {
    let d = [a[0] - b[0], a[1] - b[1]];
    (d, d[0] * d[0] + d[1] * d[1])
}

/// 乱数で決めた配置から、[`descend_from`]で計算する。
fn descend(energy: &impl Energy, rng: &mut Rng) -> Option<Vec<Point>> {
    let points = (0..energy.len())
        .map(|_| {
            [(); 2].map(|_| {
                let value = f64::from(rng.next() % 10000) / 10000.0;
                if rng.next().is_multiple_of(2) { value } else { -value }
            })
        })
        .collect();
    descend_from(energy, points, rng)
}

/// 勾配が最大のノードを選び、ニュートン法で動かすことを収束するまで繰り返す。
/// 途中で値が発散した場合は`None`を返す。
fn descend_from(energy: &impl Energy, mut points: Vec<Point>, rng: &mut Rng) -> Option<Vec<Point>> {
    let n = energy.len();
    let mut gradient = vec![[0.0; 2]; n];
    let mut total = 0.0;
    for i in 0..n {
        for j in i + 1..n {
            let (d, squared) = difference(points[i], points[j]);
            let (value, slope) = energy.pair(i, j, squared);
            total += value;
            for h in 0..2 {
                gradient[i][h] += slope * d[h];
                gradient[j][h] -= slope * d[h];
            }
        }
    }

    for _ in 0..MAX_UPDATES {
        let mut target = 0;
        let mut max = dot(&gradient[0], &gradient[0]);
        for (j, g) in gradient.iter().enumerate().skip(1) {
            let norm = dot(g, g);
            if norm > max {
                target = j;
                max = norm;
            }
        }
        if !max.is_finite() {
            return None;
        }
        if max < CONVERGED {
            break;
        }

        let others = || (0..n).filter(|&j| j != target);
        let mut hessian = [[0.0; 2]; 2];
        let mut diagonal = 0.0;
        for j in others() {
            let (d, squared) = difference(points[target], points[j]);
            let (same, cross) = energy.curvature(target, j, squared);
            diagonal += same.abs();
            hessian[0][0] += same;
            hessian[1][1] += same;
            hessian[0][0] += cross * d[0] * d[0];
            hessian[1][0] += cross * d[1] * d[0];
            hessian[1][1] += cross * d[1] * d[1];
        }

        // 移動によって目的関数が下がる場合だけ採用する
        let accept = |step: Point| {
            let mut benefit = 0.0;
            for j in others() {
                let (d, squared) = difference(points[target], points[j]);
                benefit += energy.pair(target, j, squared).0;
                let moved = [d[0] + step[0], d[1] + step[1]];
                benefit -= energy.pair(target, j, dot(&moved, &moved)).0;
            }
            benefit > 0.0 && benefit.abs() < total
        };
        let step = solve(hessian, gradient[target]).filter(|&s| accept(s)).unwrap_or_else(|| {
            let step = Step { gradient: gradient[target], hessian, diagonal, accept: &accept };
            energy.fallback(&step, rng)
        });

        gradient[target] = [0.0; 2];
        for j in (0..n).filter(|&j| j != target) {
            let (d, squared) = difference(points[target], points[j]);
            let slope = energy.pair(target, j, squared).1;
            for h in 0..2 {
                gradient[j][h] += slope * d[h];
            }
            let moved = [d[0] + step[0], d[1] + step[1]];
            let slope = energy.pair(target, j, dot(&moved, &moved)).1;
            for h in 0..2 {
                gradient[target][h] += slope * moved[h];
                gradient[j][h] -= slope * moved[h];
            }
        }
        for h in 0..2 {
            points[target][h] += step[h];
        }
    }
    Some(points)
}

/// 2元連立方程式をコレスキー分解で解く。正定値でなければ`None`を返す。
fn solve(a: [Point; 2], b: Point) -> Option<Point> {
    if a[0][0] < MIN_PIVOT {
        return None;
    }
    let l00 = a[0][0].sqrt();
    let l10 = a[1][0] / l00;
    let pivot = a[1][1] - l10 * l10;
    if pivot < MIN_PIVOT {
        return None;
    }
    let l11 = pivot.sqrt();
    let y0 = b[0] / l00;
    let y1 = (b[1] - l10 * y0) / l11;
    let x1 = y1 / l11;
    let x0 = (y0 - l10 * x1) / l00;
    Some([x0, x1])
}

/// クロスエントロピー法。隣接ノードを引き寄せ、隣接しないノードを遠ざける。
struct CrossEntropy {
    adjacent: Vec<Vec<bool>>,
}

impl CrossEntropy {
    fn new(graph: &Graph) -> Self {
        let mut adjacent = vec![vec![false; graph.len()]; graph.len()];
        for (i, row) in graph.iter().enumerate() {
            for &j in row {
                adjacent[i][j] = true;
            }
        }
        Self { adjacent }
    }
}

impl Energy for CrossEntropy {
    fn len(&self) -> usize {
        self.adjacent.len()
    }

    // C版ではノードの重みがすべて1で、2ノードの重みの和は常に2になる。
    // そのため0.5 * 2 * squaredはsquaredそのものになる。
    fn pair(&self, i: usize, j: usize, squared: f64) -> (f64, f64) {
        if self.adjacent[i][j] {
            (squared, -2.0)
        } else {
            (-(1.0 - (-squared).exp()).ln(), 2.0 / (squared.exp() - 1.0))
        }
    }

    fn curvature(&self, i: usize, j: usize, squared: f64) -> (f64, f64) {
        if self.adjacent[i][j] {
            (2.0, 0.0)
        } else {
            let (grow, shrink) = (squared.exp(), (-squared).exp());
            (-2.0 / (grow - 1.0), 4.0 / (grow + shrink - 2.0))
        }
    }

    fn fallback(&self, step: &Step, _: &mut Rng) -> Point {
        step.gradient.map(|g| g / step.diagonal)
    }
}

/// ばねモデル法の配置から始めて、ばねモデル法とクロスエントロピー法の目的関数の和を小さくする
/// (論文にない追加の手法)。
///
/// 結ばれたノードが近くに集まりやすくなり、近傍の保存率と交差数が良くなる。代わりに、
/// エッジの長さのばらつきは少し大きくなる。
fn mix(graph: &Graph, spring: &Spring, points: Vec<Point>) -> Vec<Point> {
    /// クロスエントロピー法の目的関数に掛ける重み。大きくすると、まとまりの中でノードが重なりやすい
    const WEIGHT: f64 = 0.3;
    const STEPS: i32 = 600;
    /// 最初の移動量。ばねモデル法の座標では、エッジの目標の長さが1になる
    const RATE: f64 = 0.05;
    /// 移動量を決めるAdam(Kingma, Ba 2015)の係数
    const DECAY: [f64; 2] = [0.9, 0.999];
    /// 同じ座標のノードで値が発散しないようにするための、距離の2乗の下限
    const MIN_SQUARED: f64 = 1.0e-9;

    let n = points.len();
    let entropy = CrossEntropy::new(graph);
    let zoom = entropy_zoom(&entropy, &points, MIN_SQUARED);
    let mut points = points;
    let mut best = (f64::INFINITY, points.clone());
    let mut moments = vec![[[0.0; 2]; 2]; n];
    for step in 1..=STEPS {
        let mut total = 0.0;
        let mut force = vec![[0.0; 2]; n];
        for i in 0..n {
            for j in i + 1..n {
                let (d, squared) = difference(points[i], points[j]);
                let squared = squared.max(MIN_SQUARED);
                let (a, pull) = spring.pair(i, j, squared);
                let (b, push) = entropy.pair(i, j, zoom * squared);
                total += a + WEIGHT * b;
                // `Spring`の係数は勾配の半分なので2倍する
                let slope = 2.0 * pull + WEIGHT * zoom * push;
                for h in 0..2 {
                    force[i][h] += slope * d[h];
                    force[j][h] -= slope * d[h];
                }
            }
        }
        if total < best.0 {
            best = (total, points.clone());
        }
        let rate = RATE * (1.0 - f64::from(step - 1) / f64::from(STEPS));
        for i in 0..n {
            for h in 0..2 {
                let f = force[i][h];
                let mut estimate = [f, f * f];
                for k in 0..2 {
                    moments[i][h][k] = DECAY[k] * moments[i][h][k] + (1.0 - DECAY[k]) * estimate[k];
                    estimate[k] = moments[i][h][k] / (1.0 - DECAY[k].powi(step));
                }
                points[i][h] += rate * estimate[0] / (estimate[1].sqrt() + 1e-12);
            }
        }
    }
    best.1
}

/// クロスエントロピー法の目的関数が最も小さくなるように配置を拡大するときの、倍率の2乗。
///
/// 2つの方法では、エッジのちょうどよい長さが違う。そろえないと、和を小さくするときに
/// 全体の大きさを奪い合う。目的関数は倍率の2乗について凸なので、傾きが0になる点を二分法で求める。
fn entropy_zoom(entropy: &CrossEntropy, points: &[Point], min_squared: f64) -> f64 {
    let (mut low, mut high) = (-10.0_f64, 10.0_f64);
    for _ in 0..40 {
        let middle = (low + high) / 2.0;
        let mut slope = 0.0;
        for i in 0..points.len() {
            for j in i + 1..points.len() {
                let squared = difference(points[i], points[j]).1.max(min_squared);
                slope -= entropy.pair(i, j, middle.exp() * squared).1 * squared;
            }
        }
        if slope > 0.0 { high = middle } else { low = middle }
    }
    ((low + high) / 2.0).exp()
}

/// ばねモデル法。最短経路長(または、指定された目標の距離)をばねの自然長とみなす。
struct Spring {
    length: Lengths,
}

impl Spring {
    fn new(graph: &Graph, lengths: Option<&Lengths>) -> Self {
        let length = lengths.cloned().unwrap_or_else(|| {
            (0..graph.len())
                .map(|i| path_lengths(graph, i).into_iter().map(|d| d.map_or(-1.0, f64::from)).collect())
                .collect()
        });
        Self { length }
    }
}

impl Energy for Spring {
    fn len(&self) -> usize {
        self.length.len()
    }

    fn pair(&self, i: usize, j: usize, squared: f64) -> (f64, f64) {
        let length = self.length[i][j];
        if squared == 0.0 {
            return (1.0, 1.0 / length);
        }
        let distance = squared.sqrt();
        let gap = 1.0 - distance / length;
        (gap * gap, gap / (length * distance))
    }

    fn curvature(&self, i: usize, j: usize, squared: f64) -> (f64, f64) {
        let length = self.length[i][j];
        let distance = squared.sqrt();
        let slope = (1.0 - distance / length) / (length * distance);
        (-slope, (1.0 / (length * length) + slope) / squared)
    }

    fn fallback(&self, step: &Step, rng: &mut Rng) -> Point {
        let g = step.gradient;
        // 勾配方向の曲率。行列は対称なので、右上の成分には左下の値を使う
        // (C版は右上の成分を設定しないまま使っていた)
        let a = step.hessian;
        let curvature =
            (a[0][0] * g[0] + a[1][0] * g[1]) * g[0] + (a[1][0] * g[0] + a[1][1] * g[1]) * g[1];
        if curvature > 1.0e-4 {
            let scale = dot(&g, &g) / curvature;
            let candidate = g.map(|v| scale * v);
            if dot(&candidate, &candidate) > 1.0e-4 && (step.accept)(candidate) {
                return candidate;
            }
        }
        let scale = f64::from(rng.next() % 100 + 1) / 1000.0;
        g.map(|v| scale * v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 重なりの数は半径の和以下の組を数える() {
        // クエリ文書(0番)の半径は12、ほかは6
        let points = [[0.0, 0.0], [18.0, 0.0], [18.0, 12.0], [100.0, 100.0]];
        assert_eq!(overlaps(&points), 2);
    }

    #[test]
    fn 重なりを取り除いても位置関係をおおむね保つ() {
        // 左右2つの塊に、それぞれ30ノードを狭い範囲へ詰め込む
        let mut rng = Rng::new(3);
        let mut jitter = || f64::from(rng.next() % 1000) / 1000.0 * 20.0;
        let points: Vec<Point> = (0..60)
            .map(|i| {
                let x = if i < 30 { 200.0 } else { 1400.0 };
                [x + jitter(), 350.0 + jitter()]
            })
            .collect();
        assert!(overlaps(&points) > 100);
        let moved = remove_overlaps(points.clone(), Fit::Stretch);
        assert_eq!(overlaps(&moved), 0);
        for p in &moved {
            assert!((0.0..=WIDTH).contains(&p[0]) && (0.0..=HEIGHT).contains(&p[1]));
        }
        // 左の塊はすべて、右の塊のどのノードよりも左にある
        let left = moved[..30].iter().map(|p| p[0]).fold(f64::NEG_INFINITY, f64::max);
        let right = moved[30..].iter().map(|p| p[0]).fold(f64::INFINITY, f64::min);
        assert!(left < right, "{left} {right}");
    }

    #[test]
    fn 縦横比を保つと距離の比が変わらない() {
        let points = vec![[0.0, 0.0], [1.0, 0.2], [3.0, 5.0], [-1.0, 2.0]];
        let moved = Fit::KeepAspect.apply(points.clone());
        let distance = |p: &[Point], i: usize, j: usize| difference(p[i], p[j]).1.sqrt();
        let scale = distance(&moved, 0, 1) / distance(&points, 0, 1);
        for i in 0..points.len() {
            assert!((0.0..=WIDTH).contains(&moved[i][0]) && (0.0..=HEIGHT).contains(&moved[i][1]));
            for j in 0..i {
                assert!((distance(&moved, i, j) / distance(&points, i, j) / scale - 1.0).abs() < 1e-6);
            }
        }
        // 縦長の配置は、横長の描画領域に合わせて回す
        let tall = Fit::KeepAspect.apply(vec![[0.0, 0.0], [0.1, 5.0], [0.0, 10.0]]);
        assert!((tall[0][0] - tall[2][0]).abs() > 0.9 * WIDTH);
    }

    #[test]
    fn 縦横比を保つ処理は広がりのない配置でも値が壊れない() {
        assert_eq!(Fit::KeepAspect.apply(vec![[3.0, 3.0]; 3]), vec![[WIDTH / 2.0, HEIGHT / 2.0]; 3]);
        for p in Fit::KeepAspect.apply(vec![[0.0, 0.0], [1.0, 1.0]]) {
            assert!((0.0..=WIDTH).contains(&p[0]) && (0.0..=HEIGHT).contains(&p[1]));
        }
    }

    #[test]
    fn kkceは結ばれたノードを相対的に近づける() {
        // 6ノードの完全グラフを3つ、1本ずつの線で輪につなぐ
        let mut graph: Graph = vec![Vec::new(); 18];
        let mut link = |a: usize, b: usize| {
            graph[a].push(b);
            graph[b].push(a);
        };
        for c in 0..3 {
            for i in 0..6 {
                for j in 0..i {
                    link(c * 6 + i, c * 6 + j);
                }
            }
            link(c * 6, (c * 6 + 7) % 18);
        }
        // まとまりの中の距離の平均を、全体の距離の平均で割った値
        let spread = |kind| {
            let points = place(kind, &graph, None, Fit::KeepAspect, 1);
            let (mut inside, mut all) = ((0.0, 0.0), (0.0, 0.0));
            for i in 0..18 {
                for j in 0..i {
                    let length = difference(points[i], points[j]).1.sqrt();
                    all = (all.0 + length, all.1 + 1.0);
                    if i / 6 == j / 6 {
                        inside = (inside.0 + length, inside.1 + 1.0);
                    }
                }
            }
            (inside.0 / inside.1) / (all.0 / all.1)
        };
        assert!(spread(LayoutType::Kkce) < spread(LayoutType::Kk));
        assert_eq!(
            place(LayoutType::Kkce, &graph, None, Fit::Stretch, 5),
            place(LayoutType::Kkce, &graph, None, Fit::Stretch, 5)
        );
    }

    #[test]
    fn 形を安定させると乱数の種が違ってもほぼ同じ形と向きになる() {
        // 長さの違う枝を持つ木。ノードの番号は順位を表す
        let edges = [(0, 1), (0, 2), (0, 3), (1, 4), (4, 5), (5, 6), (2, 7), (7, 8), (3, 9), (9, 10), (10, 11), (11, 12)];
        let mut graph: Graph = vec![Vec::new(); 13];
        for (a, b) in edges {
            graph[a].push(b);
            graph[b].push(a);
        }
        for kind in [LayoutType::Kk, LayoutType::Kkce, LayoutType::Mds, LayoutType::Se] {
            for fit in [Fit::Stretch, Fit::KeepAspect] {
                let style = Style { fit, stable: true, ..Style::default() };
                let first = arrange(kind, &graph, None, style, &[], 1);
                for p in &first {
                    assert!((0.0..=WIDTH).contains(&p[0]) && (0.0..=HEIGHT).contains(&p[1]));
                }
                for axis in 0..2 {
                    let lean: f64 = first.iter().enumerate().map(|(i, p)| (6.0 - i as f64) * p[axis]).sum();
                    assert!(lean <= 1e-3, "{kind:?} {fit:?}: 上位が左上に寄る");
                }
                for seed in 2..6 {
                    let moved = arrange(kind, &graph, None, style, &[], seed);
                    // 種は初期配置のわずかなずれに使うため、座標は完全には一致しない
                    let gaps = first.iter().zip(&moved).map(|(a, b)| difference(*a, *b).1.sqrt());
                    let mean = gaps.sum::<f64>() / first.len() as f64;
                    assert!(mean < 0.02 * WIDTH, "{kind:?} {fit:?} 種{seed}: {mean}");
                }
            }
        }
        // 選ばなければ、論文の方法のまま
        for kind in [LayoutType::Se, LayoutType::Mds, LayoutType::Ce, LayoutType::Kk] {
            assert_eq!(arrange(kind, &graph, None, Style::default(), &[], 3), place(kind, &graph, None, Fit::Stretch, 3));
        }
        // 2ノードや、すべてが同じ距離のグラフでも計算できる
        for graph in [vec![vec![1], vec![0]], vec![vec![1, 2], vec![0, 2], vec![0, 1]]] {
            let points = arrange(LayoutType::Kkce, &graph, None, Style { stable: true, ..Style::default() }, &[], 1);
            assert!(points.iter().flatten().all(|v| v.is_finite()));
        }
    }

    #[test]
    fn 前の図があると同じ文書が近い位置に残る() {
        // 6ノードの輪を5つ、輪につないだグラフから、最後の輪の一部を取り除く
        let build = |n: usize| {
            let mut graph: Graph = vec![Vec::new(); n];
            let mut link = |a: usize, b: usize| {
                if a < n && b < n && !graph[a].contains(&b) {
                    graph[a].push(b);
                    graph[b].push(a);
                }
            };
            for c in 0..5 {
                for i in 0..6 {
                    link(c * 6 + i, c * 6 + (i + 1) % 6);
                }
                link(c * 6, ((c + 1) % 5) * 6);
            }
            graph
        };
        let (large, small) = (build(30), build(27));
        for kind in [LayoutType::Kk, LayoutType::Kkce, LayoutType::Mds] {
            for fit in [Fit::Stretch, Fit::KeepAspect] {
                let style = Style { fit, stable: true, ..Style::default() };
                // 向きが違う前の図にも合わせられるように、上下を反転しておく
                let mut old = arrange(kind, &small, None, style, &[], 1);
                flip(&mut old, 1, HEIGHT);
                let moved = |points: &[Point]| {
                    points.iter().zip(&old).map(|(a, b)| difference(*a, *b).1.sqrt()).sum::<f64>() / old.len() as f64
                };
                let previous: Vec<_> = (0..30).map(|i| old.get(i).copied()).collect();
                let points = arrange(kind, &large, None, style, &previous, 1);
                assert!(points.iter().all(|p| (0.0..=WIDTH).contains(&p[0]) && (0.0..=HEIGHT).contains(&p[1])));
                let scratch = arrange(kind, &large, None, style, &[], 1);
                assert!(moved(&points) < moved(&scratch), "{kind:?} {fit:?}: {} {}", moved(&points), moved(&scratch));
                assert_eq!(points, arrange(kind, &large, None, style, &previous, 1));
                // 安定させる設定でなければ、前の図は使わない
                let plain = Style { stable: false, ..style };
                assert_eq!(arrange(kind, &large, None, plain, &previous, 1), arrange(kind, &large, None, plain, &[], 1));
                // すべて同じ位置など、計算できない前の図では、最初から計算する
                let broken = vec![Some([5.0, 5.0]); 30];
                assert!(arrange(kind, &large, None, style, &broken, 1).iter().flatten().all(|v| v.is_finite()));
            }
        }
    }

    #[test]
    fn 目標の距離は似ている線ほど短く平均は1になる() {
        // 0-1が最も似ていて、0-2が最も似ていない。0-2は、1を通る道の方が短い
        let graph: Graph = vec![vec![1, 2], vec![0, 2], vec![0, 1, 3], vec![2]];
        let distance = |i: usize, j: usize| match (i.min(j), i.max(j)) {
            (0, 1) => -1e-16,
            (1, 2) => 0.2,
            (0, 2) => 0.8,
            _ => 0.2,
        };
        // 線ごとの1 - 類似度の平均は0.3なので、長さは0.5 + 0.5 * (1 - 類似度) / 0.3になる
        let lengths = weighted_lengths(&graph, distance);
        let near = 0.5 + 0.5 * 0.2 / 0.3;
        let expected = [
            [0.0, 0.5, 0.5 + near, 0.5 + 2.0 * near],
            [0.5, 0.0, near, 2.0 * near],
            [0.5 + near, near, 0.0, near],
            [0.5 + 2.0 * near, 2.0 * near, near, 0.0],
        ];
        for (row, expected) in lengths.iter().zip(&expected) {
            for (a, b) in row.iter().zip(expected) {
                assert!((a - b).abs() < 1e-9, "{lengths:?}");
            }
        }
        // すべての線の類似度が同じなら、間にある線の本数に比例する
        let same = weighted_lengths(&graph, |_, _| 0.4);
        for (i, row) in same.iter().enumerate() {
            for (a, b) in row.iter().zip(path_lengths(&graph, i)) {
                assert!((a - f64::from(b.unwrap())).abs() < 1e-9);
            }
        }
        // すべての文書が同じ内容でも、距離は0にならない
        assert!(weighted_lengths(&graph, |_, _| 0.0).iter().enumerate().all(|(i, row)| {
            row.iter().enumerate().all(|(j, &d)| d.is_finite() && (i == j || d > 0.0))
        }));
    }

    #[test]
    fn 似ているほど線を短くすると描いた長さも短くなる() {
        // 中心から6本の線が出る木。番号が大きいほど似ていない
        let mut graph: Graph = vec![Vec::new(); 7];
        for i in 1..7 {
            graph[0].push(i);
            graph[i].push(0);
        }
        let lengths = weighted_lengths(&graph, |i, j| i.max(j) as f64 / 7.0);
        for kind in [LayoutType::Kk, LayoutType::Kkce] {
            for stable in [false, true] {
                let style = Style { fit: Fit::KeepAspect, stable, ..Style::default() };
                let points = arrange(kind, &graph, Some(&lengths), style, &[], 1);
                let drawn = |i: usize| difference(points[0], points[i]).1.sqrt();
                assert!(drawn(1) + drawn(2) < 0.8 * (drawn(5) + drawn(6)), "{kind:?} {stable}: {points:?}");
            }
        }
    }

    #[test]
    fn 重なりがなければ配置を変えない() {
        let points = vec![[16.0, 7.0], [800.0, 350.0], [1584.0, 693.0]];
        assert_eq!(remove_overlaps(points.clone(), Fit::Stretch), points);
    }

    #[test]
    fn スペクトラル法は一本道のグラフで理論解と一致する() {
        // 一本道のラプラシアンの固有ベクトルはcos(πk(i + 1/2) / n)になる
        let n = 20;
        let graph: Graph = (0..n)
            .map(|i| (0..n).filter(|&j| usize::abs_diff(i, j) == 1).collect())
            .collect();
        let expected = |k: f64| -> Vec<f64> {
            (0..n).map(|i| (std::f64::consts::PI * k * (i as f64 + 0.5) / n as f64).cos()).collect()
        };
        let points = spectral(&graph).unwrap();
        for (axis, k) in [(0, 1.0), (1, 2.0)] {
            let actual: Vec<f64> = points.iter().map(|p| p[axis]).collect();
            let expected = expected(k);
            let cosine = dot(&actual, &expected) / dot(&expected, &expected).sqrt();
            assert!((cosine.abs() - 1.0).abs() < 1e-9, "{k}番目: {cosine}");
        }
    }
}
