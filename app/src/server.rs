//! 画面の配信と、画面用のAPI。外部アプリ向けのAPIは`api`にある。

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use axum::extract::{DefaultBodyLimit, Path, Query, Request, State};
use axum::http::uri::Authority;
use axum::http::{header, HeaderValue, StatusCode, Uri};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use serde_json::json;
use utoipa::ToSchema;

use crate::api::{self, Problem, ProblemCode};
use crate::collection::{Collection, Collections};
use crate::dataset::{parse_name, Dataset};
use crate::graph::{self, Graph, GraphType};
use crate::layout::{self, Fit, LayoutType, Point, Style, HEIGHT, WIDTH};
use crate::overview::{self, Labels, MapLayout};
use crate::samples::Samples;
use crate::search::{cosine, Hit, Options, Ranking, SearchResult, Vector};
use crate::semantic::{Embedding, Semantic};
use crate::split::Splitter;
use crate::study;
use crate::task;
use crate::tokenizer::Tokenizer;
use crate::trial;
use crate::validation::thousands;

/// 受け付けるリクエストの上限
const MAX_BODY_BYTES: usize = 8 * 1024 * 1024;
/// 表示する文書数の上限
const MAX_NODES: usize = 1000;
/// 重みを変えられる単語の数と、倍率の上限
const MAX_WEIGHTS: usize = 100;
const MAX_WEIGHT: f64 = 10.0;
/// 貢献度の集まり方と一緒に返す単語の数
const CONCENTRATION_WORDS: usize = 10;
/// 話題の内容を表す単語として返す数
const TOPIC_WORDS: usize = 3;
/// 話題の内容を表す単語の、望ましい長さの上限(文字数)。読点で並べたカタカナ語は、1語につながることがある
const TOPIC_WORD_LENGTH: usize = 10;
/// 似ている文書がないときの説明
const NO_SIMILAR_DOCUMENTS: &str = "クエリ文書と共通する単語を持つ文書が見つかりませんでした。";

/// 実行ファイルに埋め込む画面のファイル。デバッグビルドでは、実行時にディスクから読む。
#[derive(rust_embed::Embed)]
#[folder = "../client"]
#[include = "index.html"]
#[include = "paper.html"]
#[include = "new.html"]
#[include = "map.html"]
#[include = "parts/*.html"]
#[include = "css/*.css"]
#[include = "js/*.js"]
#[include = "vendor/*"]
struct Assets;

pub struct App {
    /// 検索対象のデータ。`--data`から読み込んだ`default`と、APIで登録したもの
    pub collections: Collections,
    pub tokenizer: Tokenizer,
    /// 初期配置に使う乱数の種。`None`なら、CE・KK・KKCEはリクエストのたびに変える
    pub seed: Option<u32>,
    /// データを登録・削除するときに必要なトークン。`None`なら、このPCからだけトークンなしで許可する
    pub write_token: Option<String>,
    /// 意味の近さの計算に使うモデル。`None`なら、`HYBRID`の検索はできない
    pub embedding: Option<Embedding>,
    /// 起動時に取得する、公開データの状態
    pub samples: Samples,
}

/// 検索の条件。既定は論文の方法。
#[derive(Default)]
pub struct Conditions {
    pub ranking: Ranking,
    /// クエリ文書の単語の重みに掛ける倍率。0なら使わない
    pub weights: HashMap<String, f64>,
    /// 結果に含めない文書(0始まり)
    pub exclude: Option<usize>,
    /// 色の偏りが減るように、図全体の説明語をまとめて選ぶ
    pub distinct_keywords: bool,
    /// 線を結ぶときに、通常の類似度も使う
    pub blend_similarity: bool,
    /// 話題に分けて検索する文章。`None`なら分けない
    pub split_text: Option<String>,
}

/// 接続の制限。
#[derive(Clone, Default)]
pub struct Access {
    /// IPアドレスと`localhost`のほかに、URLのホスト名として許可する名前
    pub hosts: Vec<String>,
    /// ブラウザで動く別のサイトのうち、`/api/v1`の利用を許可するもの
    pub origins: Vec<HeaderValue>,
}

/// 利用者の入力が原因で処理できない場合のエラー。
#[derive(Debug)]
pub struct BadRequest(pub String);

#[derive(Deserialize)]
struct WakachiRequest {
    text: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct WakachiResponse {
    wakachi_sentence: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GraphRequest {
    pub name: String,
    pub normal_text: String,
    /// 分かち書き済みのクエリ。省略した場合は`normalText`から生成する
    pub wakachi_text: Option<String>,
    pub network_type: String,
    pub graph_type: String,
    pub search_num: String,
    pub seed: Option<u32>,
    /// 配置後にノードの重なりを取り除くかどうか(論文にない追加の処理)
    #[serde(default)]
    pub remove_overlaps: bool,
    /// 配置の縦横比を保って描画領域に収めるかどうか(論文にない追加の処理)
    #[serde(default)]
    pub keep_aspect: bool,
    /// 似た条件の図が似た形になるようにするかどうか(論文にない追加の処理)
    #[serde(default)]
    pub stable_layout: bool,
    /// 前の図での文書の位置。`stableLayout`のときに、同じ文書が近い位置に残るようにする。省略してもよい
    #[serde(default)]
    pub previous: Vec<PreviousNode>,
    /// 色の偏りが減るように、図全体の説明語をまとめて選ぶかどうか(論文にない追加の処理)
    #[serde(default)]
    pub distinct_keywords: bool,
    /// 線を結ぶときに、類似貢献度と通常の類似度の平均を使うかどうか(論文にない追加の処理)
    #[serde(default)]
    pub blend_similarity: bool,
    /// 似ている文書を結ぶ線ほど短くするかどうか(論文にない追加の処理)。`KK`と`KKCE`だけで使う
    #[serde(default)]
    pub weighted_edges: bool,
    /// クエリ文書を話題に分け、話題ごとの検索結果を交互に並べるかどうか(論文にない追加の処理)。
    /// 分けるときは、`wakachiText`ではなく`normalText`を使う
    #[serde(default)]
    pub split_topics: bool,
    /// 検索対象のコレクション。省略時は`default`
    #[serde(default)]
    pub collection: Option<String>,
    /// 順位の計算方法。`TFIDF`(論文の方法)、`BM25`、`HYBRID`。省略時は`TFIDF`
    #[serde(default)]
    pub ranking: Option<String>,
    /// クエリ文書の単語の重みに掛ける倍率。0なら、その単語を使わない
    #[serde(default)]
    pub weights: HashMap<String, f64>,
    /// 結果に含めない文書のデータ内の順番(1始まり)。検索対象の文書をクエリにしたとき、それ自身を除くのに使う
    #[serde(default)]
    pub exclude_document: Option<usize>,
}

/// 前の図での文書の位置。
#[derive(Clone, Deserialize)]
pub struct PreviousNode {
    /// 文書のデータ内の順番(1始まり)。検索対象にないクエリ文書は0
    pub document: usize,
    pub x: f64,
    pub y: f64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GraphResponse {
    pub edges: Vec<Edge>,
    pub nodes: Vec<Node>,
    /// クエリ文書の単語と、重みに占める割合。大きい順に最大20語。`weights`を反映する前の値
    pub query_words: Vec<Contribution>,
    /// クエリ文書を分けた話題。文章に出てくる順に並ぶ。`splitTopics`のときだけ含む
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub topics: Vec<TopicPart>,
    /// 実際に使った乱数の種。リクエストの`seed`に指定すると同じ配置を再現できる
    pub seed: u32,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Edge {
    pub x1: f64,
    pub y1: f64,
    pub x2: f64,
    pub y2: f64,
    pub similarity: f64,
    pub source_id: usize,
    pub source_file_name: String,
    pub target_id: usize,
    pub target_file_name: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Node {
    pub category: usize,
    pub keyword: String,
    /// クエリ文書との類似度の順位。クエリ文書自身は0
    pub rank: usize,
    /// クエリ文書との類似度(0から1)。`TFIDF`ではコサイン類似度
    pub query_similarity: f64,
    /// 類似度への貢献が大きい単語。大きい順に最大5語
    pub contributions: Vec<Contribution>,
    /// この文書を見つけた話題の番号(1始まり)。`splitTopics`のときの、検索対象の文書だけにある
    #[serde(skip_serializing_if = "Option::is_none")]
    pub topic: Option<usize>,
    /// クエリ文書は1、検索対象の文書は「行番号 + 1」
    pub id: usize,
    pub file_name: String,
    pub title: String,
    pub cx: f64,
    pub cy: f64,
    pub r: u32,
    pub color: String,
}

/// 類似度への貢献が大きい単語。
#[derive(Serialize, ToSchema)]
pub struct Contribution {
    pub word: String,
    /// クエリ文書との類似度に占める割合(0から1)
    pub share: f64,
}

impl Contribution {
    pub fn list(hit: &Hit) -> Vec<Self> {
        Self::of(&hit.top_words)
    }

    fn of(words: &[(String, f64)]) -> Vec<Self> {
        words
            .iter()
            .map(|(word, share)| Self { word: word.clone(), share: *share })
            .collect()
    }
}

/// クエリ文書を分けた話題の1つ。
#[derive(Serialize, ToSchema)]
pub struct TopicPart {
    /// 元の文章のうち、この話題の範囲。順につなげると元の文章に戻る
    pub text: String,
    /// 話題の内容を表す単語。重みの大きい順に最大3語
    pub words: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ConcentrationRequest {
    normal_text: String,
    search_num: String,
    #[serde(default)]
    collection: Option<String>,
    /// 結果に含めない文書のデータ内の順番(1始まり)
    #[serde(default)]
    exclude_document: Option<usize>,
}

/// 類似貢献度の集まり方。累積は、上位1語から順に並ぶ。
#[derive(Serialize)]
struct ConcentrationResponse {
    documents: usize,
    proposed: Vec<f64>,
    baseline: Vec<f64>,
    words: Vec<Contribution>,
}

/// 検索結果から作ったグラフと、その配置。
pub struct Placement {
    pub graph: Graph,
    /// 線を結ぶのに使った、検索結果と同じ順に並ぶベクトル
    links: Vec<Vector>,
    /// 検索結果と同じ順に並ぶ座標
    pub points: Vec<Point>,
    pub seed: u32,
}

impl Placement {
    /// 線で結ぶ2つの文書の位置と、線を結ぶのに使った類似度。同じ組は一度だけ返す。
    pub fn edges(&self) -> impl Iterator<Item = (usize, usize, f64)> + '_ {
        self.graph
            .iter()
            .enumerate()
            .flat_map(|(i, row)| row.iter().filter(move |&&k| k > i).map(move |&k| (i, k)))
            .map(|(i, k)| (i, k, cosine(&self.links[i], &self.links[k])))
    }
}

pub fn router(app: Arc<App>, access: Access) -> Router {
    let hosts: Arc<[String]> = access.hosts.into();
    Router::new()
        .route("/api/wakachi", post(wakachi))
        .route("/api/graph", post(graph_api))
        .route("/api/concentration", post(concentration_api))
        .route("/api/dataset", get(dataset_api))
        .route("/api/samples", get(samples_api))
        .route("/api/map", get(map_api))
        .route("/api/map/documents/{id}", get(map_document))
        .route("/api/study", get(study_samples).post(study_draw))
        .route("/api/study/words", post(study_words))
        .route("/api/trial", post(trial_api))
        .route("/api/task", post(task_api))
        .nest("/api/v1", api::router(access.origins))
        .fallback(asset)
        .layer(DefaultBodyLimit::max(MAX_BODY_BYTES))
        .layer(middleware::from_fn_with_state(hosts, check_host))
        .with_state(app)
}

/// 想定外のホスト名へのリクエストを断る。
///
/// 悪意のあるサイトが、自分のドメイン名の接続先をこのPCに切り替えて、ブラウザ経由で
/// 文書を読み取る攻撃(DNSリバインディング)を防ぐ。IPアドレスを直接指定した場合は起こらない。
async fn check_host(State(hosts): State<Arc<[String]>>, request: Request, next: Next) -> Response {
    let authority = match request.headers().get(header::HOST) {
        Some(value) => Authority::try_from(value.as_bytes()).ok(),
        None => request.uri().authority().cloned(),
    };
    let name = authority.as_ref().map_or("", |authority| authority.host());
    let is_address =
        name.trim_start_matches('[').trim_end_matches(']').parse::<std::net::IpAddr>().is_ok();
    if is_address
        || name.eq_ignore_ascii_case("localhost")
        || hosts.iter().any(|host| host.eq_ignore_ascii_case(name))
    {
        return next.run(request).await;
    }
    let detail = format!(
        "許可していないホスト名です: {name}\n\
         localhostかIPアドレスで開くか、起動時に--allow-hostで許可してください。"
    );
    if request.uri().path().starts_with("/api/v1/") {
        Problem::new(StatusCode::FORBIDDEN, ProblemCode::HostNotAllowed, detail).into_response()
    } else {
        (StatusCode::FORBIDDEN, detail).into_response()
    }
}

async fn asset(uri: Uri) -> Response {
    let path = match uri.path().trim_start_matches('/') {
        "" => "index.html",
        path => path,
    };
    match Assets::get(path) {
        Some(file) => {
            let data = if path.ends_with(".html") { insert_parts(&file.data).into() } else { file.data };
            let headers = [
                (header::CONTENT_TYPE, file.metadata.mimetype()),
                (header::CACHE_CONTROL, "no-cache"),
            ];
            (headers, data).into_response()
        }
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

/// HTMLの`<!-- include: parts/名前.html -->`を、部品のファイルの内容に置き換える。
/// 3つのモードのページで、同じ部品を使うための仕組み。部品の中では使えない。
fn insert_parts(html: &[u8]) -> Vec<u8> {
    let html = String::from_utf8_lossy(html);
    let mut pieces = html.split("<!-- include: ");
    let mut page = pieces.next().unwrap_or_default().to_owned();
    for piece in pieces {
        let (name, rest) = piece.split_once(" -->").unwrap_or((piece, ""));
        let part = Assets::get(name).unwrap_or_else(|| panic!("画面の部品がありません: {name}"));
        page.push_str(String::from_utf8_lossy(&part.data).trim_end());
        page.push_str(rest);
    }
    page.into_bytes()
}

async fn wakachi(State(app): State<Arc<App>>, Json(request): Json<WakachiRequest>) -> Response {
    run(move || {
        let wakachi_sentence = app.tokenizer.wakachi(&request.text).map_err(BadRequest)?;
        Ok(WakachiResponse { wakachi_sentence })
    })
    .await
}

async fn graph_api(State(app): State<Arc<App>>, Json(request): Json<GraphRequest>) -> Response {
    run(move || app.generate(request)).await
}

/// 検索結果での、類似貢献度の集まり方(画面の「手法の比較」で使う)。
async fn concentration_api(
    State(app): State<Arc<App>>,
    Json(request): Json<ConcentrationRequest>,
) -> Response {
    run(move || app.concentration(request)).await
}

/// 「追加の検討」タブに同梱しているグラフの一覧。
async fn study_samples() -> Response {
    Json(study::samples()).into_response()
}

/// 文書以外のグラフを、指定した方法で配置する(「追加の検討」タブで使う)。
async fn study_draw(Json(request): Json<study::Request>) -> Response {
    run(move || study::draw(&request).map_err(BadRequest)).await
}

#[derive(Deserialize)]
struct WordsRequest {
    collection: Option<String>,
    #[serde(default)]
    seed: u32,
}

/// 検索対象のデータから作った共起ネットワークの、線の一覧(「追加の検討」タブで使う)。
async fn study_words(State(app): State<Arc<App>>, Json(request): Json<WordsRequest>) -> Response {
    run(move || {
        let collection = app.required_collection(request.collection.as_deref())?;
        let edges = study::word_network(&collection.dataset, &app.tokenizer, request.seed).map_err(BadRequest)?;
        Ok(json!({ "edges": edges }))
    })
    .await
}

/// 検索対象の文書から多数のクエリを作り、方法を比べる(「追加の検討」タブで使う)。
async fn trial_api(State(app): State<Arc<App>>, Json(request): Json<trial::Request>) -> Response {
    run(move || {
        let collection = app.required_collection(request.collection.as_deref())?;
        trial::run(&app, &collection, &request).map_err(BadRequest)
    })
    .await
}

/// 画面を人が使い比べるための問題を作る(「人による比較」タブで使う)。
async fn task_api(State(app): State<Arc<App>>, Json(request): Json<task::Request>) -> Response {
    run(move || {
        let collection = app.required_collection(request.collection.as_deref())?;
        task::run(&app, &collection, &request).map_err(BadRequest)
    })
    .await
}

#[derive(Deserialize)]
struct MapQuery {
    layout: Option<String>,
    collection: Option<String>,
}

/// 画面用のAPIで、検索対象のコレクションを指定する。
#[derive(Deserialize)]
struct CollectionQuery {
    collection: Option<String>,
}

/// 保存したコレクションを読み込めないときの応答。
fn load_failed(message: String) -> Response {
    eprintln!("{message}");
    (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": message }))).into_response()
}

/// コレクションが見つからないときの応答。
fn no_collection(name: Option<&str>) -> Response {
    let message = format!("検索対象のデータが見つかりません: {}", name.unwrap_or(crate::collection::DEFAULT));
    (StatusCode::NOT_FOUND, Json(json!({ "error": message }))).into_response()
}

/// 文書が多すぎて地図を計算しないときの応答。
fn too_many_documents(documents: usize) -> Option<Response> {
    (documents > overview::MAX_DOCUMENTS).then(|| {
        let message = format!(
            "文書が{}件あるため、地図を作れません。地図にできるのは{}件までです。",
            thousands(documents),
            thousands(overview::MAX_DOCUMENTS)
        );
        (StatusCode::UNPROCESSABLE_ENTITY, Json(json!({ "error": message }))).into_response()
    })
}

/// コーパス全体の地図の応答。座標は小数点以下2桁に丸める。
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct MapResponse<'a> {
    layout: &'static str,
    width: f64,
    height: f64,
    radius: f64,
    x: Vec<f64>,
    y: Vec<f64>,
    /// 線で結ぶ文書の番号(0始まり)を2つずつ並べたもの
    edges: Vec<usize>,
    names: &'a [String],
    groups: &'a [usize],
    group_names: &'a [String],
    /// 分類の出どころ。`data`はデータの分類(CSVの列やフォルダ名)、`names`はファイル名から推定
    group_source: &'static str,
    /// 文書ごとの、自動で分けた話題の番号
    topics: &'a [usize],
    /// 話題の名前。文書の多い順に並び、小さな話題をまとめた「その他」は最後になる
    topic_names: &'a [String],
    seconds: f64,
    metrics: &'a overview::Metrics,
    graph: MapGraph,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct MapGraph {
    neighbors: usize,
    edges: usize,
    mutual_edges: usize,
    added_edges: usize,
    seconds: f64,
}

/// コーパス全体の地図(おまけの機能)。初回は計算に数秒かかり、以後は保存した結果を返す。
async fn map_api(State(app): State<Arc<App>>, Query(query): Query<MapQuery>) -> Response {
    let name = query.layout.as_deref().unwrap_or("TFDP");
    let Some(kind) = MapLayout::parse(name) else {
        let message = format!("layoutはPMDS、SGD、TFDPのいずれかにしてください: {name}");
        return (StatusCode::BAD_REQUEST, Json(json!({ "error": message }))).into_response();
    };
    // 多すぎると分かっているデータは、メモリに読み込まずに断る
    let summary = app.collections.summary(query.collection.as_deref().unwrap_or(crate::collection::DEFAULT));
    if let Some(response) = summary.and_then(|summary| too_many_documents(summary.documents)) {
        return response;
    }
    let collection = match app.collection_async(query.collection.as_deref()).await {
        Ok(Some(collection)) => collection,
        Ok(None) => return no_collection(query.collection.as_deref()),
        Err(message) => return load_failed(message),
    };
    if let Some(response) = too_many_documents(collection.dataset.texts.len()) {
        return response;
    }
    let shared = collection.clone();
    let shared_app = app.clone();
    let work = move || {
        let dataset = &shared.dataset;
        let labels = Labels { names: &dataset.names, categories: dataset.categories.as_deref() };
        let corpus = shared.map.corpus(&dataset.index, labels);
        let topics = shared.map.topics(&dataset.index, labels, &shared_app.tokenizer);
        (corpus, topics, shared.map.layout(&dataset.index, labels, kind))
    };
    let (corpus, topics, result) = match tokio::task::spawn_blocking(work).await {
        Ok(done) => done,
        Err(error) => {
            eprintln!("地図の計算が異常終了しました: {error}");
            let message = "地図の計算が異常終了しました。";
            return (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": message }))).into_response();
        }
    };
    let round = |v: f64| (v * 100.0).round() / 100.0;
    Json(MapResponse {
        layout: kind.code(),
        width: overview::WIDTH,
        height: overview::HEIGHT,
        radius: overview::RADIUS,
        x: result.points.iter().map(|p| round(p[0])).collect(),
        y: result.points.iter().map(|p| round(p[1])).collect(),
        edges: corpus.edges.iter().flat_map(|&(i, j)| [i, j]).collect(),
        names: &collection.dataset.names,
        groups: &corpus.groups,
        group_names: &corpus.group_names,
        group_source: if collection.dataset.categories.is_some() { "data" } else { "names" },
        topics: &topics.groups,
        topic_names: &topics.names,
        seconds: result.seconds,
        metrics: &result.metrics,
        graph: MapGraph {
            neighbors: overview::NEIGHBORS,
            edges: corpus.edges.len(),
            mutual_edges: corpus.mutual_edges,
            added_edges: corpus.added_edges,
            seconds: corpus.seconds,
        },
    })
    .into_response()
}

/// 読み込んだデータの概要と、検証の結果(警告)。
///
/// 登録したときの検証の結果を返すので、コレクションをメモリに読み込まない。
async fn dataset_api(State(app): State<Arc<App>>, Query(query): Query<CollectionQuery>) -> Response {
    let name = query.collection.as_deref().unwrap_or(crate::collection::DEFAULT);
    match app.collections.summary(name) {
        Some(summary) => Json(&*summary.report).into_response(),
        None => no_collection(query.collection.as_deref()),
    }
}

/// 公開データを取得している状態。`--samples`を付けずに起動した場合は空。
async fn samples_api(State(app): State<Arc<App>>) -> Response {
    Json(app.samples.progress()).into_response()
}

/// 地図で選んだ文書の本文。`id`はデータ内の順番(1始まり。3ファイル形式では`doc.txt`の行番号)で、
/// `/api/v1`と同じ。
async fn map_document(
    State(app): State<Arc<App>>,
    Path(id): Path<usize>,
    Query(query): Query<CollectionQuery>,
) -> Response {
    let collection = match app.collection_async(query.collection.as_deref()).await {
        Ok(Some(collection)) => collection,
        Ok(None) => return no_collection(query.collection.as_deref()),
        Err(message) => return load_failed(message),
    };
    let dataset = &collection.dataset;
    match id.checked_sub(1).filter(|&i| i < dataset.texts.len()) {
        Some(i) => Json(json!({
            "id": id,
            "name": dataset.names[i],
            "text": dataset.texts[i],
        }))
        .into_response(),
        None => {
            let message = format!("文書が見つかりません: {id}");
            (StatusCode::NOT_FOUND, Json(json!({ "error": message }))).into_response()
        }
    }
}

/// 時間のかかる計算を専用のスレッドで実行し、結果をJSONで返す。
async fn run<T, F>(work: F) -> Response
where
    T: Serialize + Send + 'static,
    F: FnOnce() -> Result<T, BadRequest> + Send + 'static,
{
    let (status, message) = match tokio::task::spawn_blocking(work).await {
        Ok(Ok(result)) => return Json(result).into_response(),
        Ok(Err(BadRequest(message))) => (StatusCode::BAD_REQUEST, message),
        Err(error) => {
            eprintln!("処理が異常終了しました: {error}");
            (StatusCode::INTERNAL_SERVER_ERROR, "処理が異常終了しました。".to_owned())
        }
    };
    (status, Json(json!({ "error": message }))).into_response()
}

/// 画面用のAPIの、検索件数の指定を読み取る。
fn parse_limit(value: &str) -> Result<usize, BadRequest> {
    value
        .parse()
        .ok()
        .filter(|n| (2..=MAX_NODES).contains(n))
        .ok_or_else(|| BadRequest(format!("searchNumの値が不正です: {value}")))
}

/// 1始まりの文書の番号を、0始まりに直す。
fn parse_exclude(id: Option<usize>) -> Result<Option<usize>, BadRequest> {
    id.map(|id| id.checked_sub(1).ok_or_else(|| BadRequest("excludeDocumentの値が不正です: 0".to_owned())))
        .transpose()
}

/// 前の図の位置を、文書の番号から引けるようにする。
fn parse_previous(nodes: &[PreviousNode]) -> Result<HashMap<usize, Point>, BadRequest> {
    let is_inside = |node: &PreviousNode| (0.0..=WIDTH).contains(&node.x) && (0.0..=HEIGHT).contains(&node.y);
    if nodes.len() > MAX_NODES || !nodes.iter().all(is_inside) {
        return Err(BadRequest("previousの値が不正です。".to_owned()));
    }
    Ok(nodes.iter().map(|node| (node.document, [node.x, node.y])).collect())
}

impl App {
    /// `dataset`を`default`のコレクションにする。APIで登録したデータの保存先は、
    /// `collections.open_store`で後から決める。
    pub fn new(dataset: Dataset, tokenizer: Tokenizer, seed: Option<u32>) -> Self {
        Self { collections: Collections::new(dataset), tokenizer, seed, write_token: None, embedding: None, samples: Samples::default() }
    }

    /// 名前を省略した場合は`default`。メモリになければ読み込むため、数秒待つことがある。
    ///
    /// `Ok(None)`はコレクションがないこと、`Err`は保存したファイルを読み込めないことを表す。
    pub fn collection(&self, name: Option<&str>) -> Result<Option<Arc<Collection>>, String> {
        self.collections.get(name.unwrap_or(crate::collection::DEFAULT), &self.tokenizer)
    }

    /// [`App::collection`]と同じ。読み込みが必要なときは、専用のスレッドで読み込む。
    pub async fn collection_async(self: &Arc<Self>, name: Option<&str>) -> Result<Option<Arc<Collection>>, String> {
        let name = name.unwrap_or(crate::collection::DEFAULT).to_owned();
        if let Some(collection) = self.collections.loaded(&name) {
            return Ok(Some(collection));
        }
        let app = self.clone();
        tokio::task::spawn_blocking(move || app.collection(Some(&name)))
            .await
            .map_err(|error| format!("コレクションの読み込みが異常終了しました: {error}"))?
    }

    /// 条件を確かめて検索する。`Err`は、条件の誤りの説明。
    pub fn search(
        &self,
        collection: &Collection,
        words: &str,
        limit: usize,
        conditions: Conditions,
    ) -> Result<SearchResult, String> {
        let Conditions { ranking, weights, exclude, distinct_keywords, blend_similarity, split_text } = conditions;
        if weights.len() > MAX_WEIGHTS {
            return Err(format!("weightsに指定できる単語は{MAX_WEIGHTS}個までです。"));
        }
        if let Some((word, weight)) = weights.iter().find(|(_, w)| !(0.0..=MAX_WEIGHT).contains(*w)) {
            return Err(format!("weightsの値は0から{MAX_WEIGHT}までにしてください: {word}は{weight}"));
        }
        let index = &collection.dataset.index;
        let semantic = match (ranking, &self.embedding) {
            (Ranking::Hybrid, None) => {
                return Err("rankingのHYBRIDは、起動時に--embeddingで意味のモデルを指定したときだけ使えます。".to_owned());
            }
            (Ranking::Hybrid, Some(embedding)) => {
                Some(Semantic::new(embedding, collection.semantic.get_or_init(|| embedding.documents(index))))
            }
            _ => None,
        };
        let options = Options { ranking, weights, exclude, distinct_keywords, blend_similarity, semantic };
        let Some(text) = split_text else {
            return Ok(index.search_with(words, limit, &options));
        };
        let splitter = collection.splitter.get_or_init(|| Splitter::new(index));
        let topics = splitter.split(&collection.dataset, &self.tokenizer, &text, exclude)?;
        Ok(index.search_topics(words, topics, limit, &options))
    }

    /// 話題の範囲と、内容を表す単語。長すぎない名詞か英単語を優先して選ぶ。
    pub fn topic_parts(&self, result: &SearchResult) -> Vec<TopicPart> {
        let part = |(topic, words): &(crate::split::Topic, Vec<(String, f64)>)| {
            let mut words: Vec<&String> = words.iter().map(|(word, _)| word).collect();
            words.sort_by_key(|word| {
                !self.tokenizer.is_topic_word(word) || word.chars().count() > TOPIC_WORD_LENGTH
            });
            TopicPart { text: topic.text.clone(), words: words.into_iter().take(TOPIC_WORDS).cloned().collect() }
        };
        result.topics.iter().map(part).collect()
    }

    /// 検索結果からグラフを作り、座標を計算する。`previous`は、前の図での各文書の位置。
    pub fn place(
        &self,
        result: &SearchResult,
        graph_type: GraphType,
        layout_type: LayoutType,
        style: Style,
        previous: &[Option<Point>],
        seed: Option<u32>,
    ) -> Placement {
        let (links, vocabulary) = result.links();
        let graph = graph::build(graph_type, &links, vocabulary);
        let seed = seed.or(self.seed).unwrap_or_else(|| {
            // SEは乱数を使わず、MDSは初期値によらず同じ解に収束する
            if layout_type.is_randomized() && !style.stable { time_seed() } else { 1 }
        });
        let lengths = (style.weighted_edges && layout_type.has_lengths())
            .then(|| layout::weighted_lengths(&graph, |i, k| 1.0 - cosine(&links[i], &links[k])));
        let points = layout::arrange(layout_type, &graph, lengths.as_ref(), style, previous, seed);
        Placement { graph, links, points, seed }
    }

    fn required_collection(&self, name: Option<&str>) -> Result<Arc<Collection>, BadRequest> {
        self.collection(name).map_err(BadRequest)?.ok_or_else(|| {
            BadRequest(format!(
                "検索対象のデータが見つかりません: {}",
                name.unwrap_or(crate::collection::DEFAULT)
            ))
        })
    }

    fn concentration(&self, request: ConcentrationRequest) -> Result<ConcentrationResponse, BadRequest> {
        let limit = parse_limit(&request.search_num)?;
        let exclude = parse_exclude(request.exclude_document)?;
        let words = self.tokenizer.wakachi(&request.normal_text).map_err(BadRequest)?;
        let collection = self.required_collection(request.collection.as_deref())?;
        let result = collection
            .dataset
            .index
            .concentration(&words, limit, exclude, CONCENTRATION_WORDS)
            .ok_or_else(|| BadRequest(NO_SIMILAR_DOCUMENTS.to_owned()))?;
        // グラフに描くだけなので、小数点以下5桁に丸めて応答を小さくする
        let round = |values: Vec<f64>| values.into_iter().map(|v| (v * 1e5).round() / 1e5).collect();
        Ok(ConcentrationResponse {
            documents: result.documents,
            proposed: round(result.proposed),
            baseline: round(result.baseline),
            words: Contribution::of(&result.words),
        })
    }

    pub fn generate(&self, request: GraphRequest) -> Result<GraphResponse, BadRequest> {
        let invalid = |name: &str, value: &str| BadRequest(format!("{name}の値が不正です: {value}"));
        let layout_type = LayoutType::parse(&request.network_type)
            .ok_or_else(|| invalid("networkType", &request.network_type))?;
        let graph_type = GraphType::parse(&request.graph_type)
            .ok_or_else(|| invalid("graphType", &request.graph_type))?;
        let limit = parse_limit(&request.search_num)?;
        let ranking = match &request.ranking {
            Some(name) => Ranking::parse(name).ok_or_else(|| invalid("ranking", name))?,
            None => Ranking::default(),
        };
        let exclude = parse_exclude(request.exclude_document)?;
        let previous = parse_previous(&request.previous)?;

        let wakachi = match request.wakachi_text {
            Some(text) => text,
            None => self.tokenizer.wakachi(&request.normal_text).map_err(BadRequest)?,
        };
        let collection = self.required_collection(request.collection.as_deref())?;
        let dataset = &collection.dataset;
        let conditions = Conditions {
            ranking,
            weights: request.weights,
            exclude,
            distinct_keywords: request.distinct_keywords,
            blend_similarity: request.blend_similarity,
            split_text: request.split_topics.then(|| request.normal_text.clone()),
        };
        let result = self.search(&collection, &wakachi, limit, conditions).map_err(BadRequest)?;
        if result.hits.len() < 2 {
            return Err(BadRequest(NO_SIMILAR_DOCUMENTS.to_owned()));
        }

        // 検索対象の文書をクエリにしたときは、前の図のその文書の位置を引き継ぐ
        let number = |hit: &Hit| hit.document.or(exclude).map_or(0, |document| document + 1);
        let previous: Vec<_> = result.hits.iter().map(|hit| previous.get(&number(hit)).copied()).collect();
        let placement = self.place(
            &result,
            graph_type,
            layout_type,
            Style {
                fit: Fit::new(request.keep_aspect),
                stable: request.stable_layout,
                remove_overlaps: request.remove_overlaps,
                weighted_edges: request.weighted_edges,
            },
            &previous,
            request.seed,
        );

        let query_name = parse_name(&request.name);
        let nodes: Vec<Node> = result
            .hits
            .iter()
            .zip(&placement.points)
            .enumerate()
            .map(|(i, (hit, point))| {
                let (id, file_name, title) = match hit.document {
                    None => (1, &query_name, &request.normal_text),
                    Some(d) => (d + 2, &dataset.names[d], &dataset.texts[d]),
                };
                Node {
                    category: hit.group,
                    keyword: hit.keyword.clone(),
                    rank: i,
                    query_similarity: hit.similarity,
                    contributions: Contribution::list(hit),
                    topic: hit.topic.map(|topic| topic + 1),
                    id,
                    file_name: file_name.clone(),
                    title: title.clone(),
                    cx: point[0],
                    cy: point[1],
                    r: layout::radius(i),
                    color: color(hit.group),
                }
            })
            .collect();
        let edges = placement
            .edges()
            .map(|(i, k, similarity)| Edge {
                x1: nodes[i].cx,
                y1: nodes[i].cy,
                x2: nodes[k].cx,
                y2: nodes[k].cy,
                similarity,
                source_id: nodes[i].id,
                source_file_name: nodes[i].file_name.clone(),
                target_id: nodes[k].id,
                target_file_name: nodes[k].file_name.clone(),
            })
            .collect();
        Ok(GraphResponse {
            edges,
            nodes,
            query_words: Contribution::of(&result.query_words),
            topics: self.topic_parts(&result),
            seed: placement.seed,
        })
    }
}

fn time_seed() -> u32 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(1, |t| t.subsec_nanos() ^ t.as_secs() as u32)
}

/// グループ番号から色を決める。
fn color(category: usize) -> String {
    let x = (category as u32).wrapping_mul(2_654_435_761);
    let channel = |shift: u32| 64 + ((x >> shift) & 0x7f);
    format!("#{:02X}{:02X}{:02X}", channel(0), channel(8), channel(16))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `.dockerignore`にないファイルは、Dockerのイメージを作るときに埋め込まれない(ビルドは成功する)。
    #[test]
    fn 画面のファイルをdockerのビルドにも渡す() {
        let allowed = include_str!("../../.dockerignore");
        let files: Vec<_> = Assets::iter().collect();
        for file in ["index.html", "paper.html", "new.html", "map.html", "parts/head.html", "css/base.css", "js/main.js", "js/map.js", "vendor/mermaid.min.js"] {
            assert!(files.iter().any(|f| f == file), "{file}が埋め込まれていない");
        }
        // フォルダの中のファイルは、フォルダごと許可する
        for name in files.iter().map(|file| file.split('/').next().unwrap()) {
            let line = format!("!client/{name}");
            assert!(allowed.lines().any(|l| l.trim() == line), ".dockerignoreに{line}がない");
        }
    }

    #[test]
    fn どのモードのページにも部品を差し込む() {
        let used: std::collections::HashSet<String> = ["index.html", "paper.html", "new.html"]
            .into_iter()
            .flat_map(|name| {
                let source = String::from_utf8(Assets::get(name).unwrap().data.into_owned()).unwrap();
                let page = String::from_utf8(insert_parts(source.as_bytes())).unwrap();
                assert!(!page.contains("<!-- include"), "{name}");
                // 同じidが2つあると、画面の処理が片方にしか働かない
                let mut ids = std::collections::HashSet::new();
                for id in page.split(" id=\"").skip(1).map(|rest| rest.split('"').next().unwrap()) {
                    assert!(ids.insert(id.to_owned()), "{name}に、idが{id}の要素が2つある");
                }
                for id in ["box-form", "query-text", "box-network", "box-quality", "mode-links", "template-network"] {
                    assert!(ids.contains(id), "{name}に{id}がない");
                }
                let names: Vec<_> = source
                    .split("<!-- include: ")
                    .skip(1)
                    .map(|rest| rest.split(" -->").next().unwrap().to_owned())
                    .collect();
                names
            })
            .collect();
        for part in Assets::iter().filter(|file| file.starts_with("parts/")) {
            assert!(used.contains(part.as_ref()), "{part}を使うページがない");
        }
    }
}
