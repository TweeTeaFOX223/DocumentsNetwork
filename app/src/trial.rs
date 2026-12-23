//! 「追加の検討」タブの、多数のクエリによる検証(論文にない追加の機能)。
//!
//! 検索対象の文書からクエリを自動で作り、方法ごとの値をクエリ1つずつ返す。平均と誤差は画面で計算する。
//! 同じ種なら同じクエリになるため、画面は少しずつ計算を頼み、途中で止められる。
//!
//! どれも計算による測定で、人による評価ではない。

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicUsize, Ordering};

use serde::{Deserialize, Serialize};

use crate::collection::Collection;
use crate::dataset::Dataset;
use crate::graph::{self, Graph, GraphType};
use crate::layout::{self, Fit, LayoutType, Point, Style};
use crate::overview;
use crate::rng::Rng;
use crate::search::{Index, Options, Ranking, SearchResult, Vector};
use crate::semantic::Semantic;
use crate::server::{App, Conditions};
use crate::split::{self, Method, Splitter, Topic, Unit};

/// 図に入れる文書の数。論文と同じく、クエリ文書も数える
const NODES: usize = 100;
/// これより少ない図は測らない
const MIN_NODES: usize = 30;
/// 1度に計算を頼めるクエリの数
const MAX_COUNT: usize = 500;
/// 読む件数
const READ: usize = 20;
/// 自動の正解にする、元の文書の検索結果の件数
const JUDGED: usize = 10;
/// クエリに使う、1つの文書の文の数の上限
const MAX_UNITS: usize = 60;
/// 「似た文書」ボタンに出す件数
const SIMILAR: usize = 10;
/// 読んでも関連文書が見つからない件数が、これに達したら別の文書へ移る
const MISSES: usize = 5;
/// 分類を正解に使うために必要な、同じ分類の文書の数
const MIN_CATEGORY: usize = 5;
/// 画面で色を付ける説明語の数
const COLORS: usize = 7;
/// 説明語を消す実験で使う、クエリの単語の数と、調べる文書の順位
const DELETION_WORDS: usize = 60;
const DELETION_RANKS: [usize; 6] = [2, 5, 10, 20, 40, 70];
/// 記事の冒頭から続きを探すときの、冒頭の文字数
const HEAD: usize = 40;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    /// 図、一覧、話題分割などの読み方(報告の9章、10.3、11章)
    Reading,
    /// 話題の分け方の正確さ(10.5)
    Split,
    /// 先行研究の分け方との比較(10.7)
    Methods,
    /// 配置方法(2.2、3.1、4.1、4.5、4.7)
    Layout,
    /// 図を壊したときの、指標の変化(3.4)
    Damage,
    /// 描き直したときと、件数を変えたときの変化(5.1、5.2)
    Stability,
    /// 線を結ぶ類似度(6.1、6.2)
    Links,
    /// 説明語の偏りと、消したときの変化(7.3、7.4)
    Keywords,
    /// 検索方法(8.1)
    Search,
    /// 類似貢献度の集中(2.1)
    Concentration,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Request {
    #[serde(default)]
    pub collection: Option<String>,
    kind: Kind,
    #[serde(default = "one")]
    seed: u32,
    /// 何番目のクエリから計算するか
    #[serde(default)]
    offset: usize,
    count: usize,
    /// `reading`で、1つのクエリにつなぐ文書の数(1から3)
    #[serde(default = "two")]
    topics: usize,
    /// `keywords`で使う検索方法
    #[serde(default)]
    ranking: Ranking,
    /// `search`で、冒頭の代わりに前半をクエリにする
    #[serde(default)]
    half: bool,
}

fn one() -> u32 {
    1
}

fn two() -> usize {
    2
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Reply {
    rows: Vec<&'static str>,
    metrics: Vec<Metric>,
    /// ほかの行と比べる基準にする行
    base: Option<usize>,
    /// 最も良い方法の割合を数える、先頭からの行の数
    contest: Option<usize>,
    /// クエリ、方法、指標の順に並ぶ値。測れない値は`null`
    values: Vec<Table>,
    /// 条件に合わず、測らなかったクエリの数
    skipped: usize,
    /// 使える文書が残っているかどうか
    has_more: bool,
}

type Table = Vec<Vec<Option<f64>>>;

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
struct Metric {
    name: &'static str,
    digits: u8,
    is_percent: bool,
    /// 大きいほど良ければ`true`、小さいほど良ければ`false`、良し悪しを決めない値は`None`
    is_high: Option<bool>,
    /// 正解の決め方。`auto`は検索結果から自動で決めたもの、`category`はデータの分類
    judge: Option<&'static str>,
}

const fn metric(name: &'static str, digits: u8, is_high: Option<bool>) -> Metric {
    Metric { name, digits, is_percent: false, is_high, judge: None }
}

const fn percent(name: &'static str, is_high: Option<bool>) -> Metric {
    Metric { name, digits: 1, is_percent: true, is_high, judge: None }
}

const HIGH: Option<bool> = Some(true);
const LOW: Option<bool> = Some(false);

struct Context<'a> {
    app: &'a App,
    collection: &'a Collection,
    dataset: &'a Dataset,
    splitter: &'a Splitter,
    request: &'a Request,
    /// 文書ごとの分類の番号。分類のない文書は`None`
    categories: Vec<Option<usize>>,
}

pub fn run(app: &App, collection: &Collection, request: &Request) -> Result<Reply, String> {
    if !(1..=MAX_COUNT).contains(&request.count) || request.offset > 1_000_000 {
        return Err(format!("countは1から{MAX_COUNT}までにしてください: {}", request.count));
    }
    if !(1..=3).contains(&request.topics) {
        return Err(format!("topicsは1から3までにしてください: {}", request.topics));
    }
    if request.ranking == Ranking::Hybrid && app.embedding.is_none() {
        return Err("rankingのHYBRIDは、起動時に--embeddingで意味のモデルを指定したときだけ使えます。".to_owned());
    }
    let dataset = &collection.dataset;
    if dataset.index.len() < MIN_NODES {
        return Err(format!("この実験には、文書が{MIN_NODES}件以上必要です。"));
    }
    let context = Context {
        app,
        collection,
        dataset,
        splitter: collection.splitter.get_or_init(|| Splitter::new(&dataset.index)),
        request,
        categories: categories(dataset),
    };
    let (rows, metrics, base) = columns(app, request);
    let size = match request.kind {
        Kind::Reading => request.topics,
        // 1つの話題に1件、2〜3個の話題に最大3件
        Kind::Split | Kind::Methods => 4,
        _ => 1,
    };
    let order = split::shuffled(dataset.index.len(), request.seed);
    let sets: Vec<&[usize]> = order.chunks_exact(size).skip(request.offset).take(request.count).collect();
    let has_more = order.len() / size > request.offset + sets.len();
    let tables = if request.kind == Kind::Search {
        context.search(&sets.iter().map(|set| set[0]).collect::<Vec<_>>())?
    } else {
        parallel(sets.len(), |i| context.measure(sets[i], request.offset + i))?
    };
    let values: Vec<Table> = tables.into_iter().flatten().collect();
    debug_assert!(values.iter().all(|t| t.len() == rows.len() && t.iter().all(|row| row.len() == metrics.len())));
    Ok(Reply {
        skipped: sets.len() - values.len(),
        rows,
        metrics,
        base,
        contest: (request.kind == Kind::Layout).then_some(4),
        values,
        has_more,
    })
}

/// 表の行、列、比べる基準の行。
fn columns(app: &App, request: &Request) -> (Vec<&'static str>, Vec<Metric>, Option<usize>) {
    match request.kind {
        Kind::Reading => {
            let mut metrics = vec![metric("関連文書の合計", 2, HIGH)];
            if request.topics > 1 {
                metrics.push(metric("最も少ない話題の件数", 2, HIGH));
                metrics.push(metric("α-nDCG", 3, HIGH));
            }
            let with = |judge| metrics.iter().map(move |m| Metric { judge: Some(judge), ..*m });
            (READINGS.to_vec(), with("auto").chain(with("category")).collect(), Some(0))
        }
        Kind::Split => (
            SPLIT_LENGTHS.iter().map(|&(name, _)| name).collect(),
            vec![
                percent("区切りの一致率（話題2〜3個）", HIGH),
                percent("話題の数が正しい（話題2〜3個）", HIGH),
                percent("区切りの一致率（話題1個）", HIGH),
                percent("話題の数が正しい（話題1個）", HIGH),
            ],
            None,
        ),
        Kind::Methods => (
            METHODS.iter().map(|&(name, _)| name).collect(),
            vec![
                percent("3文まで：区切りの一致率（話題2〜3個）", HIGH),
                percent("3文まで：話題の数が正しい（話題2〜3個）", HIGH),
                percent("3文まで：話題の数が正しい（話題1個）", HIGH),
                percent("60文まで：区切りの一致率（話題2〜3個）", HIGH),
                percent("60文まで：話題の数が正しい（話題2〜3個）", HIGH),
                percent("60文まで：話題の数が正しい（話題1個）", HIGH),
            ],
            Some(0),
        ),
        Kind::Layout => {
            let mut metrics = QUALITY.to_vec();
            metrics.push(metric("似ているほど線が短い（順位相関）", 2, HIGH));
            metrics.push(metric("近い順に20件読んで見つかる件数", 2, HIGH));
            (LAYOUTS.iter().map(|variant| variant.name).collect(), metrics, Some(3))
        }
        Kind::Damage => (DAMAGES.iter().map(|&(name, _)| name).collect(), QUALITY.to_vec(), Some(0)),
        Kind::Stability => (
            STABILITIES.iter().map(|(variant, _)| variant.name).collect(),
            vec![
                percent("描き直しても近い5件が同じ割合", HIGH),
                metric("描き直したときの形のずれ", 2, LOW),
                metric("1割減らしたときの移動（px）", 0, LOW),
                metric("5割増やしたときの移動（px）", 0, LOW),
            ],
            Some(0),
        ),
        Kind::Links => (
            vec!["類似貢献度（論文）", "類似貢献度と通常の類似度を半分ずつ", "通常の類似度", "参考：無作為に結んだ場合"],
            vec![
                percent("同じ説明語の文書を結ぶ線", HIGH),
                percent("同じ分類の文書を結ぶ線", HIGH),
                metric("線の数", 0, None),
            ],
            Some(0),
        ),
        Kind::Keywords => (
            vec!["説明語（論文）", "説明語（色の偏りを減らす）", "ほかの共通する単語から無作為"],
            vec![
                percent("1つの説明語が半分を超える図", LOW),
                percent("7つの説明語で色が付く文書", HIGH),
                percent("その単語を除くと100件から外れる", HIGH),
                percent("その単語だけで100件に入る", HIGH),
            ],
            Some(0),
        ),
        Kind::Search => {
            let mut rows = vec!["TF-IDF（論文）", "BM25"];
            if app.embedding.is_some() {
                rows.push("BM25＋意味");
            }
            (rows, vec![percent("1位に入る", HIGH), percent("10位以内に入る", HIGH), metric("順位の逆数（MRR）", 3, HIGH)], Some(0))
        }
        Kind::Concentration => (
            vec!["類似貢献度（論文）", "比較法"],
            vec![
                metric("累積が0.5に達する語数", 1, LOW),
                metric("累積が0.8に達する語数", 1, LOW),
                metric("上位10語の累積", 3, HIGH),
            ],
            Some(0),
        ),
    }
}

/// 読み方。並びは[`Context::reading`]と同じ。
const READINGS: [&str; 11] = [
    "普通の一覧",
    "論文の図の線をたどる",
    "半分ずつ混ぜた図の線をたどる",
    "通常の類似度の図の線をたどる",
    "一覧の「似た文書」ボタン",
    "画面で近い順（ばねモデル法）",
    "画面で近い順（t-FDP＋重なりの除去）",
    "多様化（xQuAD）",
    "話題ごとに検索",
    "話題ごとに検索＋「似た文書」ボタン",
    "参考：正しい区切りで検索＋ボタン",
];

/// 比べる分け方。最初の行を、差を求める基準にする。
const METHODS: [(&str, Method); 5] = [
    ("検索結果にもとづく話題分割", Method::Results),
    ("単語の近さ（同じ式）", Method::Words),
    ("隣の文との検索結果の重なり", Method::Overlap),
    ("阿部ほかの方法（基準を自動で決める）", Method::Related),
    ("阿部ほかの方法（論文の設定）", Method::RelatedFixed),
];

const SPLIT_LENGTHS: [(&str, usize); 4] =
    [("1つの文書から3文まで", 3), ("5文まで", 5), ("8文まで", 8), ("60文まで", MAX_UNITS)];

const DAMAGES: [(&str, usize); 5] = [
    ("元の図（ばねモデル法）", 0),
    ("10%の位置を入れ替える", 10),
    ("25%の位置を入れ替える", 25),
    ("50%の位置を入れ替える", 50),
    ("すべての位置を入れ替える", 100),
];

/// 図の評価指標。並びは[`quality`]と同じ。
const QUALITY: [Metric; 7] = [
    metric("近傍の保存率", 3, HIGH),
    metric("ストレス", 4, LOW),
    metric("紛らわしい文書の数", 1, LOW),
    metric("交差数", 0, LOW),
    percent("隠れた割合", LOW),
    metric("on", 1, LOW),
    metric("cv", 1, LOW),
];

struct Variant {
    name: &'static str,
    kind: LayoutType,
    style: Style,
}

const PAPER: Style = Style { fit: Fit::Stretch, stable: false, remove_overlaps: false, weighted_edges: false };
const EVEN: Style = Style { fit: Fit::KeepAspect, ..PAPER };

const LAYOUTS: [Variant; 10] = [
    Variant { name: "スペクトラル法（SE）", kind: LayoutType::Se, style: PAPER },
    Variant { name: "多次元尺度法（MDS）", kind: LayoutType::Mds, style: PAPER },
    Variant { name: "クロスエントロピー法（CE）", kind: LayoutType::Ce, style: PAPER },
    Variant { name: "ばねモデル法（KK、論文の推奨）", kind: LayoutType::Kk, style: PAPER },
    Variant { name: "KK＋縦横比を保つ", kind: LayoutType::Kk, style: EVEN },
    Variant { name: "混合法（KKCE）", kind: LayoutType::Kkce, style: PAPER },
    Variant { name: "KKCE＋縦横比を保つ", kind: LayoutType::Kkce, style: EVEN },
    Variant { name: "ストレス最小化法＋縦横比を保つ", kind: LayoutType::Sgd, style: EVEN },
    Variant {
        name: "t-FDP＋縦横比を保つ＋重なりの除去",
        kind: LayoutType::Tfdp,
        style: Style { remove_overlaps: true, ..EVEN },
    },
    Variant {
        name: "KKCE＋縦横比を保つ＋重なりの除去＋似ているほど線を短くする",
        kind: LayoutType::Kkce,
        style: Style { remove_overlaps: true, weighted_edges: true, ..EVEN },
    },
];

/// 図の安定性で比べる方法と、前の図の位置から計算するかどうか。
const STABILITIES: [(Variant, bool); 6] = [
    (Variant { name: "ばねモデル法（KK、論文の推奨）", kind: LayoutType::Kk, style: PAPER }, false),
    (Variant { name: "KK＋縦横比を保つ", kind: LayoutType::Kk, style: EVEN }, false),
    (Variant { name: "KKCE", kind: LayoutType::Kkce, style: PAPER }, false),
    (Variant { name: "KKCE＋縦横比を保つ", kind: LayoutType::Kkce, style: EVEN }, false),
    (
        Variant {
            name: "KKCE＋縦横比を保つ＋始める位置と向きを決める",
            kind: LayoutType::Kkce,
            style: Style { stable: true, ..EVEN },
        },
        false,
    ),
    (
        Variant { name: "上に加え、前の図から計算する", kind: LayoutType::Kkce, style: Style { stable: true, ..EVEN } },
        true,
    ),
];

impl Variant {
    /// `distance`は、文書の組ごとの「1 - 線を結ぶのに使った類似度」。
    fn draw(&self, graph: &Graph, distance: &[Vec<f64>], previous: &[Option<Point>], seed: u32) -> Vec<Point> {
        let lengths = self.style.weighted_edges.then(|| layout::weighted_lengths(graph, |i, k| distance[i][k]));
        layout::arrange(self.kind, graph, lengths.as_ref(), self.style, previous, seed)
    }
}

/// ベクトルから作った、文書の組ごとの距離(1 - コサイン類似度)とグラフ。
struct Links {
    distance: Vec<Vec<f64>>,
    graph: Graph,
}

impl Links {
    fn new(vectors: &[Vector], vocabulary: usize) -> Self {
        let distance = graph::distances(vectors, vocabulary);
        Self { graph: graph::build(GraphType::Knn, vectors, vocabulary), distance }
    }

    /// クエリ文書を除いた、線で結ばれた文書。似ている順に並び、番号はクエリ文書の次を0とする。
    fn neighbors(&self, document: usize) -> Vec<usize> {
        let own = document + 1;
        let mut near: Vec<usize> = self.graph[own].iter().copied().filter(|&k| k > 0).collect();
        near.sort_by(|&a, &b| self.distance[own][a].total_cmp(&self.distance[own][b]).then(a.cmp(&b)));
        near.into_iter().map(|k| k - 1).collect()
    }

    /// 「似た文書」ボタンに出す文書。`among`は、その中から選ぶ文書。
    fn similar(&self, document: usize, among: &[usize]) -> Vec<usize> {
        let row = &self.distance[document + 1];
        let mut near: Vec<usize> = among.iter().copied().filter(|&k| k != document).collect();
        near.sort_by(|&a, &b| row[a + 1].total_cmp(&row[b + 1]).then(a.cmp(&b)));
        near.truncate(SIMILAR);
        near
    }
}

/// 話題ごとの関連文書。
type Judge = Vec<HashSet<usize>>;

impl Context<'_> {
    fn measure(&self, set: &[usize], number: usize) -> Result<Option<Table>, String> {
        match self.request.kind {
            Kind::Reading => self.reading(set),
            Kind::Split => self.split(set, number).map(Some),
            Kind::Methods => self.methods(set, number).map(Some),
            Kind::Layout => Ok(self.layout(set[0])),
            Kind::Damage => Ok(self.damage(set[0], number)),
            Kind::Stability => Ok(self.stability(set[0])),
            Kind::Links => Ok(self.links(set[0])),
            Kind::Keywords => self.keywords(set[0], number),
            Kind::Concentration => Ok(self.concentration(set[0])),
            Kind::Search => unreachable!("検索方法の比較は、まとめて計算する"),
        }
    }

    /// 文書をクエリにして、その文書自身を除いて検索した結果。少なすぎれば`None`。
    fn neighbors(&self, document: usize, limit: usize, options: Options) -> Option<SearchResult> {
        let options = Options { exclude: Some(document), ..options };
        let result = self.dataset.index.search_with(&self.dataset.index.text(document), limit, &options);
        (result.hits.len() >= MIN_NODES).then_some(result)
    }

    fn reading(&self, set: &[usize]) -> Result<Option<Table>, String> {
        let index = &self.dataset.index;
        let mut sources = Vec::new();
        for &document in set {
            sources.push(split::leading_units(&self.dataset.texts[document], &self.app.tokenizer, MAX_UNITS)?);
        }
        // 話題が1つのときは、文を1つおきに分け、片方で検索し、もう片方で正解を決める。
        // 分けないと、正解を決める検索が普通の一覧と同じになり、一覧が必ず満点になる
        let hidden = if let [units] = &mut sources[..] {
            let (shown, hidden): (Vec<_>, Vec<_>) =
                std::mem::take(units).into_iter().enumerate().partition(|(i, _)| i % 2 == 0);
            *units = shown.into_iter().map(|(_, unit)| unit).collect();
            Some(vec![hidden.into_iter().map(|(_, unit)| unit).collect::<Vec<Unit>>()])
        } else {
            None
        };
        let judged = hidden.as_ref().unwrap_or(&sources);
        if judged.iter().any(Vec::is_empty) {
            return Ok(None);
        }
        let auto: Judge = judged
            .iter()
            .map(|units| {
                let scores = self.splitter.scores(&count(index, units.iter().map(|unit| (unit, 1.0))), set);
                best(&scores, JUDGED).into_iter().collect()
            })
            .collect();
        let owners: Vec<usize> = sources.iter().enumerate().flat_map(|(i, units)| vec![i; units.len()]).collect();
        let units: Vec<Unit> = sources.into_iter().flatten().collect();
        let blocks = self.splitter.assign(self.dataset, &self.app.tokenizer, Method::Results, &units, set)?;

        let options = Options { blend_similarity: true, ..Options::default() };
        let limit = NODES + 1 + set.len();
        let query = join(&units);
        let topics = |blocks: &[usize]| -> Vec<Topic> {
            let count = blocks.last().map_or(0, |last| last + 1);
            let member = |b| units.iter().zip(blocks).filter(move |(_, block)| **block == b).map(|(unit, _)| unit);
            (0..count).map(|b| Topic { text: String::new(), words: join(member(b)) }).collect()
        };
        let whole = without(index.search_with(&query, limit, &options), set);
        if whole.hits.len() < MIN_NODES || auto.iter().any(HashSet::is_empty) {
            return Ok(None);
        }
        let split = without(index.search_topics(&query, topics(&blocks), limit, &options), set);
        let correct = (set.len() > 1).then(|| without(index.search_topics(&query, topics(&owners), limit, &options), set));

        // 位置は、クエリ文書を除いた順位(0始まり)で表す
        let documents = documents(&whole);
        let all: Vec<usize> = (0..documents.len()).collect();
        let contributions: Vec<Vector> = whole.hits.iter().map(|hit| hit.contribution.clone()).collect();
        let paper = Links::new(&contributions, whole.vocabulary);
        let (blended, size) = whole.links();
        let blended = Links::new(&blended, size);
        let ordinary = ordinary(&whole);
        let screen = [&LAYOUTS[3], &LAYOUTS[8]].map(|variant| variant.draw(&paper.graph, &paper.distance, &[], 1));
        let diverse = (set.len() > 1).then(|| self.diversify(&query, &units, set, &documents));
        let split_links = self::ordinary(&split);
        let correct = correct.map(|result| (self::ordinary(&result), result));

        let measure = |judge: &Judge| -> Table {
            let is_relevant = |document: usize| judge.iter().any(|topic| topic.contains(&document));
            let at = |i: usize| is_relevant(documents[i]);
            let name = |order: Vec<usize>| -> Vec<usize> { order.into_iter().map(|i| documents[i]).collect() };
            let follow = |links: &Links| name(browse(&all, &at, &|i| links.neighbors(i)));
            let near = |points: &[Point]| name(read_nearest(documents.len(), &at, &|a, b| length(points, a + 1, b + 1)));
            // 話題ごとの列を、それぞれ「似た文書」ボタンで読み、1件ずつ交互に並べる
            let columns = |result: &SearchResult, links: &Links| {
                let documents = self::documents(result);
                let count = result.topics.len().max(1);
                let lists = (0..count).map(|topic| {
                    let own: Vec<usize> =
                        (0..documents.len()).filter(|&i| result.hits[i + 1].topic.unwrap_or(0) == topic).collect();
                    let order = browse(&own, &|i| is_relevant(documents[i]), &|i| links.similar(i, &own));
                    order.into_iter().map(|i| documents[i]).collect::<Vec<_>>()
                });
                alternate(&lists.collect::<Vec<_>>())
            };
            let orders = [
                Some(documents.clone()),
                Some(follow(&paper)),
                Some(follow(&blended)),
                Some(follow(&ordinary)),
                Some(name(browse(&all, &at, &|i| ordinary.similar(i, &all)))),
                Some(near(&screen[0])),
                Some(near(&screen[1])),
                diverse.clone(),
                Some(self::documents(&split)),
                Some(columns(&split, &split_links)),
                correct.as_ref().map(|(links, result)| columns(result, links)),
            ];
            let width = if set.len() > 1 { 3 } else { 1 };
            orders
                .into_iter()
                .map(|order| match order {
                    Some(order) => score(&order, judge).into_iter().take(width).map(Some).collect(),
                    None => vec![None; width],
                })
                .collect()
        };
        let mut table = measure(&auto);
        let by_category = self.category_judge(set).map(|judge| measure(&judge));
        for (i, row) in table.iter_mut().enumerate() {
            let missing = vec![None; row.len()];
            row.extend(by_category.as_ref().map_or(missing, |other| other[i].clone()));
        }
        Ok(Some(table))
    }

    /// 同じ分類の文書を正解にする。分類がない、小さすぎる、話題の間で同じ場合は`None`。
    fn category_judge(&self, set: &[usize]) -> Option<Judge> {
        let own: Vec<usize> = set.iter().map(|&document| self.categories[document]).collect::<Option<_>>()?;
        if own.iter().collect::<HashSet<_>>().len() < own.len() {
            return None;
        }
        own.into_iter()
            .map(|category| {
                let same = self.categories.iter().enumerate().filter(|(_, c)| **c == Some(category));
                let documents: HashSet<usize> = same.map(|(i, _)| i).filter(|i| !set.contains(i)).collect();
                (documents.len() >= MIN_CATEGORY).then_some(documents)
            })
            .collect()
    }

    /// xQuAD(Santosほか 2010)。クエリの文を観点とみなし、まだ拾えていない文に合う文書から選ぶ。
    fn diversify(&self, query: &str, units: &[Unit], set: &[usize], list: &[usize]) -> Vec<usize> {
        let index = &self.dataset.index;
        // 短い文は検索結果が偏るため、前後の文も半分の重みで使う
        let aspects: Vec<Vec<f64>> = (0..units.len())
            .map(|i| {
                let near = (i.saturating_sub(1)..=i + 1).filter_map(|k| Some((units.get(k)?, if k == i { 1.0 } else { 0.5 })));
                let scores = self.splitter.scores(&count(index, near), set);
                let top = list.iter().map(|&document| scores[document]).fold(1e-12, f64::max);
                list.iter().map(|&document| scores[document] / top).collect()
            })
            .collect();
        debug_assert!(!query.is_empty());
        let mut left = vec![1.0; units.len()];
        let mut rest: Vec<usize> = (0..list.len()).collect();
        let mut order = Vec::new();
        while order.len() < READ && !rest.is_empty() {
            let gain = |i: usize| left.iter().zip(&aspects).map(|(left, aspect)| left * aspect[i]).sum::<f64>();
            let mut chosen = 0;
            let mut largest = f64::NEG_INFINITY;
            for (position, &i) in rest.iter().enumerate() {
                let value = gain(i);
                if value > largest {
                    (chosen, largest) = (position, value);
                }
            }
            let i = rest.remove(chosen);
            left.iter_mut().zip(&aspects).for_each(|(left, aspect)| *left *= 1.0 - 0.999 * aspect[i]);
            order.push(list[i]);
        }
        order
    }

    /// 文書の先頭から`length`文までをつなぎ、元の文書の境目を当てる。区切りの一致率と、話題の数が正しいかどうか。
    fn accuracy(&self, method: Method, sources: &[usize], length: usize) -> Result<[Option<f64>; 2], String> {
        let mut units = Vec::new();
        let mut owners = Vec::new();
        for (owner, &document) in sources.iter().enumerate() {
            units.extend(split::leading_units(&self.dataset.texts[document], &self.app.tokenizer, length)?);
            owners.resize(units.len(), owner);
        }
        let blocks = self.splitter.assign(self.dataset, &self.app.tokenizer, method, &units, sources)?;
        let count = blocks.last().map_or(0, |last| last + 1);
        Ok([Some(split::agreement(&blocks, &owners)), Some(f64::from(count == sources.len()))])
    }

    fn split(&self, set: &[usize], number: usize) -> Result<Table, String> {
        let row = |&(_, length): &(&str, usize)| -> Result<Vec<Option<f64>>, String> {
            let several = self.accuracy(Method::Results, &set[1..3 + number % 2], length)?;
            Ok([several, self.accuracy(Method::Results, &set[..1], length)?].concat())
        };
        SPLIT_LENGTHS.iter().map(row).collect()
    }

    fn methods(&self, set: &[usize], number: usize) -> Result<Table, String> {
        let row = |&(_, method): &(&str, Method)| -> Result<Vec<Option<f64>>, String> {
            let mut row = Vec::new();
            for length in [SPLIT_LENGTHS[0].1, MAX_UNITS] {
                row.extend(self.accuracy(method, &set[1..3 + number % 2], length)?);
                row.push(self.accuracy(method, &set[..1], length)?[1]);
            }
            Ok(row)
        };
        METHODS.iter().map(row).collect()
    }

    fn layout(&self, document: usize) -> Option<Table> {
        let result = self.neighbors(document, NODES, Options::default())?;
        let links = Links::new(&contributions(&result), result.vocabulary);
        let hops = hops(&links.graph);
        let row = |variant: &Variant| {
            let points = variant.draw(&links.graph, &links.distance, &[], 1);
            let (far, long): (Vec<f64>, Vec<f64>) =
                edges(&links.graph).map(|(i, k)| (links.distance[i][k], length(&points, i, k))).unzip();
            // クエリ文書自身の検索結果の上位を、正解の代わりにする
            let order = read_nearest(points.len() - 1, &|i| i < JUDGED, &|a, b| length(&points, a + 1, b + 1));
            let found = order.iter().filter(|&&i| i < JUDGED).count() as f64;
            let mut row = quality(&links.graph, &hops, &points);
            row.extend([correlation(&far, &long), Some(found)]);
            row
        };
        Some(LAYOUTS.iter().map(row).collect())
    }

    fn damage(&self, document: usize, number: usize) -> Option<Table> {
        let result = self.neighbors(document, NODES, Options::default())?;
        let links = Links::new(&contributions(&result), result.vocabulary);
        let hops = hops(&links.graph);
        let points = LAYOUTS[3].draw(&links.graph, &links.distance, &[], 1);
        // クエリ文書は丸の大きさが違うため、動かさない
        let order: Vec<usize> = split::shuffled(points.len() - 1, self.seed(number)).into_iter().map(|i| i + 1).collect();
        let row = |&(_, share): &(&str, usize)| {
            let mut moved = points.clone();
            let chosen = &order[..order.len() * share / 100];
            // 選んだ文書は無作為な順に並んでいるため、1つずつずらせば無作為な入れ替えになる
            for (i, &from) in chosen.iter().enumerate() {
                moved[chosen[(i + 1) % chosen.len()]] = points[from];
            }
            quality(&links.graph, &hops, &moved)
        };
        Some(DAMAGES.iter().map(row).collect())
    }

    fn stability(&self, document: usize) -> Option<Table> {
        let more = NODES * 3 / 2;
        let result = self.neighbors(document, more, Options::default())?;
        let contributions = contributions(&result);
        let base = contributions.len().min(NODES);
        let links = |count: usize| Links::new(&contributions[..count], result.vocabulary);
        let (middle, fewer) = (links(base), links(base * 9 / 10));
        // 検索結果が足りなければ、増やす場合は測らない
        let larger = (contributions.len() == more).then(|| links(more));
        let row = |(variant, follows): &(Variant, bool)| {
            let first = variant.draw(&middle.graph, &middle.distance, &[], 1);
            let again = variant.draw(&middle.graph, &middle.distance, &[], 2);
            let moved = |links: &Links| {
                let count = links.graph.len();
                let previous: Vec<Option<Point>> =
                    if *follows { (0..count).map(|i| first.get(i).copied()).collect() } else { Vec::new() };
                // アプリは、図の形を安定させる設定がなければ、描くたびに乱数の種を変える
                let seed = if variant.style.stable { 1 } else { 2 };
                let points = variant.draw(&links.graph, &links.distance, &previous, seed);
                let shared = count.min(base);
                let total: f64 = (0..shared).map(|i| (points[i][0] - first[i][0]).hypot(points[i][1] - first[i][1])).sum();
                total / shared as f64
            };
            vec![
                // 前の図から計算する方法は、同じ条件なら同じ図になる
                (!follows).then(|| same_neighbors(&first, &again)),
                (!follows).then(|| shape_difference(&first, &again)),
                Some(moved(&fewer)),
                larger.as_ref().map(moved),
            ]
        };
        Some(STABILITIES.iter().map(row).collect())
    }

    fn links(&self, document: usize) -> Option<Table> {
        let result = self.neighbors(document, NODES, Options { blend_similarity: true, ..Options::default() })?;
        let (blended, size) = result.links();
        let graphs = [
            Links::new(&contributions(&result), result.vocabulary).graph,
            Links::new(&blended, size).graph,
            ordinary(&result).graph,
            // すべての組を結ぶ
            (0..result.hits.len()).map(|i| (0..result.hits.len()).filter(|&k| k != i).collect()).collect(),
        ];
        let documents = documents(&result);
        let category = |i: usize| self.categories[documents[i - 1]];
        let row = |(number, graph): (usize, &Graph)| {
            // クエリ文書の線は、どの方法でも結ばれ方が特別なので数えない
            let pairs: Vec<(usize, usize)> = edges(graph).filter(|&(i, _)| i > 0).collect();
            let keyword = share(pairs.iter().map(|&(i, k)| result.hits[i].group == result.hits[k].group));
            let known = pairs.iter().filter_map(|&(i, k)| Some(category(i)? == category(k)?));
            vec![keyword, share(known), (number < 3).then_some(pairs.len() as f64)]
        };
        Some(graphs.iter().enumerate().map(row).collect())
    }

    fn keywords(&self, document: usize, number: usize) -> Result<Option<Table>, String> {
        let ranking = self.request.ranking;
        let search = |words: &str, limit, distinct_keywords, weights: HashMap<String, f64>| {
            let conditions =
                Conditions { ranking, weights, exclude: Some(document), distinct_keywords, ..Conditions::default() };
            self.app.search(self.collection, words, limit, conditions)
        };
        let whole = self.dataset.index.text(document);
        let mut table = Vec::new();
        for distinct in [false, true] {
            let result = search(&whole, NODES, distinct, HashMap::new())?;
            if result.hits.len() < MIN_NODES {
                return Ok(None);
            }
            let mut sizes: HashMap<usize, usize> = HashMap::new();
            for hit in &result.hits[1..] {
                *sizes.entry(hit.group).or_default() += 1;
            }
            let mut sizes: Vec<usize> = sizes.into_values().collect();
            sizes.sort_unstable_by(|a, b| b.cmp(a));
            let count = result.hits.len() - 1;
            let colored = sizes.iter().take(COLORS).sum::<usize>() as f64 / count as f64;
            table.push(vec![Some(f64::from(2 * sizes[0] > count)), Some(colored)]);
        }
        table.push(vec![None, None]);

        let text = self.app.tokenizer.wakachi(&self.dataset.texts[document])?;
        let query = text.split_ascii_whitespace().take(DELETION_WORDS).collect::<Vec<_>>().join(" ");
        let [paper, distinct] = [search(&query, NODES + 1, false, HashMap::new())?, search(&query, NODES + 1, true, HashMap::new())?];
        let mut rng = Rng::new(self.seed(number));
        let mut results = vec![(Vec::new(), Vec::new()); 3];
        for rank in DELETION_RANKS {
            let (Some(hit), Some(other)) = (paper.hits.get(rank), distinct.hits.get(rank)) else { continue };
            let common: Vec<&String> = hit
                .contribution
                .iter()
                .filter(|(_, value)| *value > 0.0)
                .filter_map(|&(term, _)| self.dataset.index.words().get(term as usize))
                .filter(|word| **word != hit.keyword)
                .collect();
            let random = (!common.is_empty()).then(|| common[rng.next() as usize % common.len()].as_str());
            let words = [Some(hit.keyword.as_str()), Some(other.keyword.as_str()), random];
            for (word, (removed, alone)) in words.into_iter().zip(&mut results) {
                let Some(word) = word else { continue };
                let remains = |result: SearchResult| result.hits.iter().any(|h| h.document == hit.document);
                removed.push(!remains(search(&query, NODES + 1, false, HashMap::from([(word.to_owned(), 0.0)]))?));
                alone.push(remains(search(word, NODES + 1, false, HashMap::new())?));
            }
        }
        for (row, (removed, alone)) in table.iter_mut().zip(results) {
            row.extend([share(removed.into_iter()), share(alone.into_iter())]);
        }
        Ok(Some(table))
    }

    /// 文書の一部をクエリにし、残りの部分を見つけられるかを調べる。
    ///
    /// クエリにした部分が検索対象に残らないように、残りの部分だけの索引を作って使う。選んだ文書だけを
    /// 短くすると、長さの違いが順位に影響するため、すべての文書から同じように取り除く。
    fn search(&self, documents: &[usize]) -> Result<Vec<Option<Table>>, String> {
        let cut = |text: &str| -> Option<usize> {
            let length = text.chars().count();
            let head = if self.request.half { length / 2 } else { HEAD };
            (length >= 2 * HEAD).then(|| text.char_indices().nth(head).map_or(text.len(), |(position, _)| position))
        };
        let rests: Vec<String> = self.dataset.texts.iter().map(|text| text[cut(text).unwrap_or(0)..].to_owned()).collect();
        let rests = self.app.tokenizer.wakachi_all(&rests)?;
        let index = Index::new(rests.iter().map(String::as_str));
        let vectors = self.app.embedding.as_ref().map(|embedding| (embedding, embedding.documents(&index)));
        parallel(documents.len(), |i| {
            let text = &self.dataset.texts[documents[i]];
            let Some(position) = cut(text) else { return Ok(None) };
            let query = self.app.tokenizer.wakachi(&text[..position])?;
            let rank = |ranking: Ranking| {
                let semantic = match (ranking, &vectors) {
                    (Ranking::Hybrid, Some((embedding, vectors))) => Some(Semantic::new(embedding, vectors)),
                    _ => None,
                };
                let result = index.search_with(&query, 11, &Options { ranking, semantic, ..Options::default() });
                result.hits.iter().filter_map(|hit| hit.document).position(|document| document == documents[i])
            };
            let mut rankings = vec![Ranking::Tfidf, Ranking::Bm25];
            if vectors.is_some() {
                rankings.push(Ranking::Hybrid);
            }
            let row = |ranking: Ranking| {
                let position = rank(ranking);
                vec![
                    Some(f64::from(position == Some(0))),
                    Some(f64::from(position.is_some())),
                    Some(position.map_or(0.0, |p| 1.0 / (p + 1) as f64)),
                ]
            };
            Ok(Some(rankings.into_iter().map(row).collect()))
        })
    }

    fn concentration(&self, document: usize) -> Option<Table> {
        let index = &self.dataset.index;
        let result = index.concentration(&index.text(document), NODES, Some(document), 0)?;
        if result.documents < MIN_NODES {
            return None;
        }
        let row = |values: &[f64]| {
            // 丸め誤差で、最後の値が1に届かないことがある
            let reach = |level: f64| values.iter().position(|&v| v >= level - 1e-9).map(|i| (i + 1) as f64);
            vec![reach(0.5), reach(0.8), values.get(9).or(values.last()).copied()]
        };
        Some(vec![row(&result.proposed), row(&result.baseline)])
    }

    /// クエリごとに違う乱数の種。
    fn seed(&self, number: usize) -> u32 {
        self.request.seed.wrapping_mul(7919).wrapping_add(number as u32)
    }
}

/// 文書ごとの分類。データに分類がなければ、地図と同じ規則でファイル名から推定する。
pub(crate) fn categories(dataset: &Dataset) -> Vec<Option<usize>> {
    if let Some(categories) = &dataset.categories {
        let mut numbers: HashMap<&str, usize> = HashMap::new();
        return categories
            .iter()
            .map(|category| {
                let next = numbers.len();
                (!category.is_empty()).then(|| *numbers.entry(category).or_insert(next))
            })
            .collect();
    }
    let (groups, names) = overview::groups(&dataset.names);
    if names.len() < 2 {
        return vec![None; dataset.names.len()];
    }
    groups.into_iter().map(Some).collect()
}

/// `f`を0から`count - 1`まで並列に計算する。画面の操作が遅くならないように、使うスレッドは半分までにする。
fn parallel<T: Send>(count: usize, f: impl Fn(usize) -> Result<T, String> + Sync) -> Result<Vec<T>, String> {
    let next = AtomicUsize::new(0);
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get().div_ceil(2)).min(count);
    let mut done = std::thread::scope(|scope| {
        let work = || {
            let mut done = Vec::new();
            loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                if i >= count {
                    return Ok::<_, String>(done);
                }
                done.push((i, f(i)?));
            }
        };
        let workers: Vec<_> = (0..threads).map(|_| scope.spawn(work)).collect();
        let mut all = Vec::new();
        for worker in workers {
            all.extend(worker.join().map_err(|_| "実験の計算が異常終了しました")??);
        }
        Ok::<_, String>(all)
    })?;
    done.sort_by_key(|&(i, _)| i);
    Ok(done.into_iter().map(|(_, value)| value).collect())
}

fn join<'a>(units: impl IntoIterator<Item = &'a Unit>) -> String {
    units.into_iter().flat_map(|unit| &unit.words).map(String::as_str).collect::<Vec<_>>().join(" ")
}

/// 検索対象にある単語の、重みを付けた出現回数。
fn count<'a>(index: &Index, units: impl Iterator<Item = (&'a Unit, f64)>) -> HashMap<u32, f64> {
    let mut counts = HashMap::new();
    for (unit, weight) in units {
        for term in unit.words.iter().filter_map(|word| index.term(word)) {
            *counts.entry(term).or_default() += weight;
        }
    }
    counts
}

/// 点数の高い順に最大`limit`件の文書。
fn best(scores: &[f64], limit: usize) -> Vec<usize> {
    let mut order: Vec<usize> = (0..scores.len()).filter(|&i| scores[i] > 0.0).collect();
    order.sort_by(|&a, &b| scores[b].total_cmp(&scores[a]).then(a.cmp(&b)));
    order.truncate(limit);
    order
}

/// クエリに使った文書を検索結果から除き、`NODES`件にそろえる。
fn without(mut result: SearchResult, set: &[usize]) -> SearchResult {
    let keep: Vec<bool> =
        result.hits.iter().map(|hit| hit.document.is_none_or(|document| !set.contains(&document))).collect();
    let mut flags = keep.iter();
    result.hits.retain(|_| *flags.next().expect("同じ数だけある"));
    result.hits.truncate(NODES);
    if let Some(vectors) = &mut result.ordinary {
        let mut flags = keep.iter();
        vectors.retain(|_| *flags.next().expect("同じ数だけある"));
        vectors.truncate(NODES);
    }
    result
}

/// クエリ文書を除いた、検索結果の文書。
fn documents(result: &SearchResult) -> Vec<usize> {
    result.hits.iter().filter_map(|hit| hit.document).collect()
}

fn contributions(result: &SearchResult) -> Vec<Vector> {
    result.hits.iter().map(|hit| hit.contribution.clone()).collect()
}

/// 通常の類似度で結んだグラフ。
fn ordinary(result: &SearchResult) -> Links {
    Links::new(result.ordinary.as_ref().expect("通常の類似度も使う条件で検索した"), result.vocabulary)
}

/// 線で結ばれた組。同じ組は一度だけ返す。
fn edges(graph: &Graph) -> impl Iterator<Item = (usize, usize)> + '_ {
    graph.iter().enumerate().flat_map(|(i, row)| row.iter().filter(move |&&k| k > i).map(move |&k| (i, k)))
}

fn length(points: &[Point], a: usize, b: usize) -> f64 {
    (points[a][0] - points[b][0]).hypot(points[a][1] - points[b][1])
}

fn share(values: impl Iterator<Item = bool>) -> Option<f64> {
    let (count, hits) = values.fold((0, 0), |(count, hits), value| (count + 1, hits + usize::from(value)));
    (count > 0).then(|| hits as f64 / count as f64)
}

/// 似た文書へ移りながら`READ`件まで読む動きを再現する(Smucker, Allan 2006の幅優先に近い読み方)。
///
/// 続けて`MISSES`件外れるか、関連文書が読んだ文書の半分に満たなくなったら、すでに見つけた関連文書の
/// `next`へ移る。
fn browse(list: &[usize], is_relevant: &dyn Fn(usize) -> bool, next: &dyn Fn(usize) -> Vec<usize>) -> Vec<usize> {
    struct Reader<'a> {
        is_relevant: &'a dyn Fn(usize) -> bool,
        next: &'a dyn Fn(usize) -> Vec<usize>,
        seen: HashSet<usize>,
        order: Vec<usize>,
    }
    impl Reader<'_> {
        fn read(&mut self, list: &[usize], is_first: bool) {
            let mut found = VecDeque::new();
            let (mut missed, mut read, mut hits) = (0, 0, 0);
            for &i in list {
                if self.order.len() >= READ {
                    return;
                }
                if !self.seen.insert(i) {
                    continue;
                }
                self.order.push(i);
                read += 1;
                if (self.is_relevant)(i) {
                    (missed, hits) = (0, hits + 1);
                    found.push_back(i);
                } else {
                    missed += 1;
                }
                if 2 * hits < read || missed >= MISSES {
                    self.follow(&mut found);
                    if missed >= MISSES && !is_first {
                        return;
                    }
                }
            }
            self.follow(&mut found);
        }

        fn follow(&mut self, found: &mut VecDeque<usize>) {
            while self.order.len() < READ {
                let Some(i) = found.pop_front() else { return };
                let list = (self.next)(i);
                self.read(&list, false);
            }
        }
    }
    let mut reader = Reader { is_relevant, next, seen: HashSet::new(), order: Vec::new() };
    reader.read(list, true);
    reader.order
}

/// すでに見つけた関連文書に、画面で最も近い文書から`READ`件まで読む。見つかるまでは順位の順に読む。
fn read_nearest(count: usize, is_relevant: &dyn Fn(usize) -> bool, distance: &dyn Fn(usize, usize) -> f64) -> Vec<usize> {
    let mut nearest = vec![f64::INFINITY; count];
    let mut rest: Vec<usize> = (0..count).collect();
    let mut order = Vec::new();
    while order.len() < READ && !rest.is_empty() {
        let mut chosen = 0;
        for position in 1..rest.len() {
            if nearest[rest[position]] < nearest[rest[chosen]] {
                chosen = position;
            }
        }
        let i = rest.remove(chosen);
        order.push(i);
        if is_relevant(i) {
            rest.iter().for_each(|&k| nearest[k] = nearest[k].min(distance(i, k)));
        }
    }
    order
}

/// 列を1件ずつ交互に並べる。同じ文書は、先に出た方だけを残す。
fn alternate(columns: &[Vec<usize>]) -> Vec<usize> {
    let mut seen = HashSet::new();
    let mut columns: Vec<_> = columns.iter().map(|column| column.iter().copied()).collect();
    let mut order = Vec::new();
    loop {
        let before = order.len();
        for column in &mut columns {
            order.extend(column.find(|&document| seen.insert(document)));
        }
        if order.len() == before {
            return order;
        }
    }
}

/// 先頭から`READ`件の、関連文書の合計、最も少ない話題の件数、α-nDCG(α = 0.5)。
fn score(order: &[usize], judge: &Judge) -> [f64; 3] {
    let topics = |document: usize| -> Vec<usize> { (0..judge.len()).filter(|&t| judge[t].contains(&document)).collect() };
    let gain = |seen: &[i32], topics: &[usize]| topics.iter().map(|&t| 0.5f64.powi(seen[t])).sum::<f64>();
    let discount = |rank: usize| ((rank + 2) as f64).log2();
    let mut seen = vec![0; judge.len()];
    let (mut found, mut actual) = (0, 0.0);
    for (rank, &document) in order.iter().take(READ).enumerate() {
        let own = topics(document);
        found += usize::from(!own.is_empty());
        actual += gain(&seen, &own) / discount(rank);
        own.iter().for_each(|&t| seen[t] += 1);
    }
    let least = seen.iter().copied().min().unwrap_or(0);

    // 理想の並びは、加点の大きい文書を1つずつ選んで近似する
    let mut left: HashMap<Vec<usize>, usize> = HashMap::new();
    for document in judge.iter().flatten().collect::<HashSet<_>>() {
        *left.entry(topics(*document)).or_default() += 1;
    }
    let mut left: Vec<(Vec<usize>, usize)> = left.into_iter().collect();
    left.sort();
    let mut seen = vec![0; judge.len()];
    let mut ideal = 0.0;
    for rank in 0..READ {
        let rest = left.iter_mut().filter(|(_, count)| *count > 0);
        let Some((own, count)) = rest.max_by(|a, b| gain(&seen, &a.0).total_cmp(&gain(&seen, &b.0))) else { break };
        *count -= 1;
        ideal += gain(&seen, own) / discount(rank);
        own.iter().for_each(|&t| seen[t] += 1);
    }
    [found as f64, f64::from(least), if ideal > 0.0 { actual / ideal } else { 0.0 }]
}

fn hops(graph: &Graph) -> Vec<Vec<Option<u32>>> {
    (0..graph.len()).map(|i| graph::path_lengths(graph, i)).collect()
}

/// 図の評価指標。定義は画面の`quality-metrics.js`と同じで、並びは[`QUALITY`]と同じ。
fn quality(graph: &Graph, hops: &[Vec<Option<u32>>], points: &[Point]) -> Vec<Option<f64>> {
    let n = points.len();
    let segments: Vec<(usize, usize)> = edges(graph).collect();
    let lengths: Vec<f64> = segments.iter().map(|&(i, k)| length(points, i, k)).collect();
    let mean = lengths.iter().sum::<f64>() / lengths.len() as f64;
    let variance = lengths.iter().map(|l| (l - mean).powi(2)).sum::<f64>() / lengths.len() as f64;
    let cv = (mean > 0.0).then(|| variance.sqrt() / mean * 100.0);

    let (mut pairs, mut sum, mut squared) = (0.0, 0.0, 0.0);
    let (mut preserved, mut counted) = (0.0, 0.0);
    let (mut intruders, mut directions) = (0.0, 0.0);
    for i in 0..n {
        for k in i + 1..n {
            if let Some(hop) = hops[i][k] {
                let ratio = length(points, i, k) / f64::from(hop);
                pairs += 1.0;
                sum += ratio;
                squared += ratio * ratio;
            }
        }
        let mut near: Vec<(f64, usize)> = (0..n).filter(|&k| k != i).map(|k| (length(points, i, k), k)).collect();
        near.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let linked: HashSet<usize> = graph[i].iter().copied().collect();
        if linked.is_empty() {
            continue;
        }
        let common = near[..linked.len()].iter().filter(|(_, k)| linked.contains(k)).count();
        preserved += common as f64 / (2 * linked.len() - common) as f64;
        counted += 1.0;
        let others: Vec<f64> = near.iter().filter(|(_, k)| !linked.contains(k)).map(|&(d, _)| d).collect();
        for &k in &linked {
            let limit = length(points, i, k);
            intruders += others.partition_point(|&d| d <= limit) as f64;
            directions += 1.0;
        }
    }

    let side = |a: usize, b: usize, c: usize| {
        let [a, b, c] = [a, b, c].map(|i| points[i]);
        let cross = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
        if cross == 0.0 { 0.0 } else { cross.signum() }
    };
    let mut crossings = 0;
    for (s, &(a, b)) in segments.iter().enumerate() {
        for &(c, d) in &segments[s + 1..] {
            let shares = a == c || a == d || b == c || b == d;
            if !shares && side(a, b, c) * side(a, b, d) < 0.0 && side(c, d, a) * side(c, d, b) < 0.0 {
                crossings += 1;
            }
        }
    }
    vec![
        (counted > 0.0).then(|| preserved / counted),
        (pairs > 0.0 && squared > 0.0).then(|| ((pairs - sum * sum / squared) / pairs).max(0.0)),
        (directions > 0.0).then(|| intruders / directions),
        Some(f64::from(crossings)),
        Some(hidden_share(points)),
        Some(layout::overlaps(points) as f64),
        cv,
    ]
}

/// 丸の面積のうち、ほかの丸と重なり、相手の中心の方が近い部分の割合の平均。
fn hidden_share(points: &[Point]) -> f64 {
    const GRID: i32 = 10;
    let radius = |i: usize| f64::from(layout::radius(i));
    let mut hidden = 0.0;
    for i in 0..points.len() {
        let others: Vec<usize> =
            (0..points.len()).filter(|&k| k != i && length(points, i, k) < radius(i) + radius(k)).collect();
        if others.is_empty() {
            continue;
        }
        let (mut total, mut visible) = (0.0, 0.0);
        for x in -GRID..=GRID {
            for y in -GRID..=GRID {
                if x * x + y * y > GRID * GRID {
                    continue;
                }
                total += 1.0;
                let [dx, dy] = [x, y].map(|v| f64::from(v) / f64::from(GRID) * radius(i));
                let own = dx.hypot(dy);
                let rivals: Vec<f64> = others
                    .iter()
                    .map(|&k| ((points[i][0] + dx - points[k][0]).hypot(points[i][1] + dy - points[k][1]), radius(k)))
                    .filter(|&(d, r)| d <= r && d < own + 1e-9)
                    .map(|(d, _)| d)
                    .collect();
                if rivals.iter().all(|&d| d > own - 1e-9) {
                    visible += 1.0 / (rivals.len() + 1) as f64;
                }
            }
        }
        hidden += 1.0 - visible / total;
    }
    hidden / points.len() as f64
}

/// 順位相関(スピアマン)。同じ値には、順位の平均を付ける。
fn correlation(a: &[f64], b: &[f64]) -> Option<f64> {
    let ranks = |values: &[f64]| -> Vec<f64> {
        let mut order: Vec<usize> = (0..values.len()).collect();
        order.sort_by(|&i, &k| values[i].total_cmp(&values[k]));
        let mut ranks = vec![0.0; values.len()];
        for tied in order.chunk_by(|&i, &k| values[i] == values[k]) {
            let start = order.partition_point(|&i| values[i] < values[tied[0]]);
            tied.iter().for_each(|&i| ranks[i] = start as f64 + (tied.len() - 1) as f64 / 2.0);
        }
        ranks
    };
    let (a, b) = (ranks(a), ranks(b));
    let mean = (a.len() as f64 - 1.0) / 2.0;
    let product = |x: &[f64], y: &[f64]| x.iter().zip(y).map(|(x, y)| (x - mean) * (y - mean)).sum::<f64>();
    let scale = (product(&a, &a) * product(&b, &b)).sqrt();
    (scale > 0.0).then(|| product(&a, &b) / scale)
}

/// 2つの図で、文書ごとに最も近い5件が一致する割合。クエリ文書は除く。
fn same_neighbors(a: &[Point], b: &[Point]) -> f64 {
    const NEAR: usize = 5;
    let nearest = |points: &[Point], i: usize| -> HashSet<usize> {
        let mut order: Vec<usize> = (1..points.len()).filter(|&k| k != i).collect();
        order.sort_by(|&x, &y| length(points, i, x).total_cmp(&length(points, i, y)));
        order.into_iter().take(NEAR).collect()
    };
    let same: usize = (1..a.len()).map(|i| nearest(a, i).intersection(&nearest(b, i)).count()).sum();
    same as f64 / (NEAR * (a.len() - 1)) as f64
}

/// 2つの図を、回転、反転、拡大縮小して最もよく重ねたときに残る差(プロクラステス距離)。同じ形なら0。
fn shape_difference(a: &[Point], b: &[Point]) -> f64 {
    let centered = |points: &[Point]| -> Vec<Point> {
        let mean = [0, 1].map(|axis| points.iter().map(|p| p[axis]).sum::<f64>() / points.len() as f64);
        points.iter().map(|p| [p[0] - mean[0], p[1] - mean[1]]).collect()
    };
    let (a, b) = (centered(a), centered(b));
    let size = |points: &[Point]| points.iter().flatten().map(|v| v * v).sum::<f64>();
    let cross = [0, 1].map(|i| [0, 1].map(|k| a.iter().zip(&b).map(|(p, q)| p[i] * q[k]).sum::<f64>()));
    let determinant = cross[0][0] * cross[1][1] - cross[0][1] * cross[1][0];
    // 2行2列の行列の特異値の和の2乗は、要素の2乗和と、行列式の絶対値の2倍の合計になる
    let fit = cross.iter().flatten().map(|v| v * v).sum::<f64>() + 2.0 * determinant.abs();
    (1.0 - fit / (size(&a) * size(&b))).max(0.0).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 評価指標は地図の評価と一致する() {
        let graph: Graph = vec![vec![1, 2], vec![0, 2], vec![0, 1, 3], vec![2, 4], vec![3]];
        let points = vec![[0.0, 0.0], [30.0, 5.0], [10.0, 40.0], [60.0, 45.0], [62.0, 50.0]];
        let own = quality(&graph, &hops(&graph), &points);
        let expected = overview::evaluate(&graph, &points);
        assert!((own[0].unwrap() - expected.neighborhood.unwrap()).abs() < 1e-12);
        assert!((own[1].unwrap() - expected.stress.unwrap()).abs() < 1e-12);
        // 3番と4番だけが重なる。線の交差はない
        assert_eq!((own[3], own[5]), (Some(0.0), Some(1.0)));
        assert!(own[4].unwrap() > 0.0 && own[4].unwrap() < 0.4);
    }

    #[test]
    fn 紛らわしい文書と交差を数える() {
        // 線は0-1と2-3だけで、正方形の対角線になっている
        let graph: Graph = vec![vec![1], vec![0], vec![3], vec![2]];
        let points = vec![[0.0, 0.0], [100.0, 100.0], [100.0, 0.0], [0.0, 100.0]];
        let own = quality(&graph, &hops(&graph), &points);
        assert_eq!((own[0], own[2], own[3], own[4]), (Some(0.0), Some(2.0), Some(1.0), Some(0.0)));
        assert!(own[6].unwrap().abs() < 1e-9);
    }

    #[test]
    fn 関連文書が途切れたら似た文書へ移る() {
        let list: Vec<usize> = (0..40).collect();
        // 0番と、一覧の下の方にある30番台が関連し、0番から30番台へ移れる
        let is_relevant = |i: usize| i == 0 || i >= 30;
        let next = |i: usize| if i == 0 { (30..40).collect() } else { Vec::new() };
        let order = browse(&list, &is_relevant, &next);
        assert_eq!(order.len(), READ);
        assert_eq!(order[..5], [0, 1, 2, 30, 31]);
        // 関連文書がなければ、一覧をそのまま読む
        assert_eq!(browse(&list, &|_| false, &next), list[..READ]);
    }

    #[test]
    fn 画面で近い文書から読む() {
        let x = [0.0, 100.0, 50.0, 10.0, 20.0];
        let order = read_nearest(5, &|i| i == 1, &|a, b| f64::from((x[a] - x[b]) as f32).abs());
        // 0番は外れなので次は1番。その後は1番に近い順
        assert_eq!(order, [0, 1, 2, 4, 3]);
    }

    #[test]
    fn 話題が偏ると多様性の点数が下がる() {
        let judge: Judge = vec![HashSet::from([0, 1]), HashSet::from([10, 11])];
        let ideal = score(&[0, 10, 1, 11], &judge);
        assert_eq!((ideal[0], ideal[1]), (4.0, 2.0));
        assert!((ideal[2] - 1.0).abs() < 1e-12);
        let biased = score(&[0, 1, 5, 6], &judge);
        assert_eq!((biased[0], biased[1]), (2.0, 0.0));
        assert!(biased[2] < 0.7);
        assert_eq!(alternate(&[vec![1, 2, 3], vec![2, 4]]), [1, 2, 3, 4]);
    }

    #[test]
    fn 図の形の違いは回転と拡大を無視する() {
        let a: Vec<Point> = (0..12).map(|i| [f64::from(i * i % 7) * 10.0, f64::from(i * 5 % 11) * 10.0]).collect();
        let turned: Vec<Point> = a.iter().map(|p| [300.0 - 2.0 * p[1], 50.0 + 2.0 * p[0]]).collect();
        assert!(shape_difference(&a, &turned) < 1e-6);
        assert_eq!(same_neighbors(&a, &turned), 1.0);
        let mut broken = a.clone();
        broken.reverse();
        assert!(shape_difference(&a, &broken) > 0.3);
        assert!(same_neighbors(&a, &broken) < 1.0);
    }

    #[test]
    fn 順位相関は同じ値に平均の順位を付ける() {
        assert_eq!(correlation(&[1.0, 2.0, 3.0], &[10.0, 20.0, 90.0]), Some(1.0));
        assert_eq!(correlation(&[1.0, 2.0, 3.0], &[3.0, 2.0, 1.0]), Some(-1.0));
        assert_eq!(correlation(&[1.0, 1.0], &[1.0, 2.0]), None);
        let tied = correlation(&[1.0, 1.0, 2.0, 3.0], &[1.0, 2.0, 3.0, 4.0]).unwrap();
        assert!((tied - 0.9486832980505138).abs() < 1e-12);
    }
}
