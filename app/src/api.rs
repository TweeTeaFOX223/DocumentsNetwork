//! 外部アプリ向けのAPI(`/api/v1`)。仕様書は`/api/v1/openapi.json`で返す。

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::Instant;

use axum::body::Bytes;
use axum::extract::rejection::{BytesRejection, JsonRejection};
use axum::extract::{ConnectInfo, DefaultBodyLimit, FromRequest, FromRequestParts, Path, Request, State};
use axum::http::request::Parts;
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode};
use axum::middleware::map_response;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use tower_http::cors::CorsLayer;
use utoipa::openapi::security::{HttpAuthScheme, HttpBuilder, SecurityScheme};
use utoipa::{Modify, OpenApi, ToSchema};

use crate::collection::{self, Collection, Refused, Saved, Summary};
use crate::dataset::{self, Dataset};
use crate::graph::GraphType;
use crate::layout::{Fit, LayoutType, Style, HEIGHT, WIDTH};
use crate::search::{Hit, Ranking, SearchResult};
use crate::server::{App, Conditions, Contribution, TopicPart};
use crate::validation::Report;

/// 返す文書数の上限
const MAX_LIMIT: usize = 1000;
/// データを登録するリクエストの上限
pub const MAX_UPLOAD_BYTES: usize = 64 * 1024 * 1024;
/// グラフの`edges`で、クエリ文書を表すid
const QUERY_ID: usize = 0;

#[derive(OpenApi)]
#[openapi(
    info(
        title = "DocumentsNetwork API",
        description = "類似貢献度に基づいて、文章に似ている文書を検索し、ネットワーク図の座標を計算するAPI。\
                       手法を検証するための実験用で、運用中のシステムからの常時利用は想定していない。\n\n\
                       エラーはRFC 9457の形式(application/problem+json)で返す。\n\n\
                       検索対象のデータ(コレクション)は、起動時に読み込んだ`default`のほかに、\
                       `PUT /api/v1/collections/{name}`で登録できる。登録と削除は、サーバーと同じPCからだけ受け付ける。\
                       起動時に`--write-token`でトークンを指定した場合は、どのPCからでも、\
                       そのトークンを`Authorization: Bearer`で送ったときだけ受け付ける。",
        license(name = "MIT", identifier = "MIT")
    ),
    paths(
        health,
        search,
        graph,
        list_collections,
        get_collection,
        put_collection,
        delete_collection,
        openapi
    ),
    modifiers(&WriteToken)
)]
struct Specification;

/// 仕様書に、登録と削除で使うトークンの送り方を加える。
struct WriteToken;

impl Modify for WriteToken {
    fn modify(&self, document: &mut utoipa::openapi::OpenApi) {
        let scheme = HttpBuilder::new()
            .scheme(HttpAuthScheme::Bearer)
            .description(Some("起動時に`--write-token`で指定したトークン。指定していなければ不要(同じPCからだけ使える)"))
            .build();
        document
            .components
            .get_or_insert_with(Default::default)
            .add_security_scheme("writeToken", SecurityScheme::Http(scheme));
    }
}

/// 検索の条件。
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct SearchRequest {
    /// 検索する文章。単語への分割はサーバーが行う
    #[schema(min_length = 1, example = "新しいスマートフォンが発売された")]
    text: String,
    /// 返す文書数の上限
    #[serde(default = "default_limit")]
    #[schema(minimum = 1, maximum = 1000, default = 100)]
    limit: usize,
    /// 文書の本文を応答に含めるかどうか
    #[serde(default)]
    #[schema(default = false)]
    include_text: bool,
    /// 検索対象のコレクション。省略時は起動時に読み込んだ`default`
    #[schema(example = "default")]
    collection: Option<String>,
    /// 順位の計算方法。`HYBRID`を使えるかどうかは、`/health`の`rankings`で確認できる
    #[serde(default)]
    ranking: Ranking,
    /// 検索する文章に含まれる単語の重みに掛ける倍率。0ならその単語を使わず、省略した単語は1になる。
    /// 最大100語、値は0から10まで。文章にない単語は無視する
    #[serde(default)]
    #[schema(example = json!({"スマートフォン": 3, "発売": 0}))]
    weights: HashMap<String, f64>,
    /// 色の偏りが減るように、検索結果全体の説明語をまとめて選ぶかどうか(論文にない追加の処理)。
    /// 順位、類似度、貢献の割合、グラフの線は変わらない
    #[serde(default)]
    #[schema(default = false)]
    distinct_keywords: bool,
    /// 文章を話題に分け、話題ごとの検索結果を1件ずつ交互に並べるかどうか(論文にない追加の処理)。
    /// 話題の数は、文章と検索対象から自動で決まる。コレクションで最初に使うときは、準備に数秒かかることがある
    #[serde(default)]
    #[schema(default = false)]
    split_topics: bool,
}

/// グラフの条件。`text`以外を省略すると、推奨の設定になる。
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct GraphRequest {
    /// 検索する文章。単語への分割はサーバーが行う
    #[schema(min_length = 1, example = "新しいスマートフォンが発売された")]
    text: String,
    /// グラフに含める文書数の上限。クエリ文書は数えない
    #[serde(default = "default_limit")]
    #[schema(minimum = 1, maximum = 1000, default = 100)]
    limit: usize,
    /// 文書の本文を応答に含めるかどうか
    #[serde(default)]
    #[schema(default = false)]
    include_text: bool,
    #[serde(default)]
    layout: LayoutType,
    #[serde(default)]
    graph: GraphType,
    /// 初期配置の乱数の種。同じ条件で同じ値を指定すると、同じ配置になる
    seed: Option<u32>,
    /// 配置後にノードの重なりを取り除くかどうか(論文にない追加の処理)。半径はクエリ文書を12、
    /// ほかの文書を6として扱う
    #[serde(default)]
    #[schema(default = false)]
    remove_overlaps: bool,
    /// 配置の縦横比を保つかどうか(論文にない追加の処理)。`false`では、描画領域いっぱいに
    /// 縦と横を別々の倍率で広げる。`true`では、最も大きく描ける角度に回し、同じ倍率で広げる
    #[serde(default)]
    #[schema(default = false)]
    keep_aspect: bool,
    /// 似た条件の図が似た形になるようにするかどうか(論文にない追加の処理)。`KK`と`KKCE`は、
    /// 乱数の代わりに多次元尺度法の配置から計算を始める。どの配置方法でも、順位の高い文書が左上に
    /// 寄る向きにそろえる。`true`で`seed`を省略すると、種は1になる
    #[serde(default)]
    #[schema(default = false)]
    stable_layout: bool,
    /// 検索対象のコレクション。省略時は起動時に読み込んだ`default`
    #[schema(example = "default")]
    collection: Option<String>,
    /// 順位の計算方法。`HYBRID`を使えるかどうかは、`/health`の`rankings`で確認できる
    #[serde(default)]
    ranking: Ranking,
    /// 検索する文章に含まれる単語の重みに掛ける倍率。0ならその単語を使わず、省略した単語は1になる。
    /// 最大100語、値は0から10まで。文章にない単語は無視する
    #[serde(default)]
    #[schema(example = json!({"スマートフォン": 3, "発売": 0}))]
    weights: HashMap<String, f64>,
    /// 色の偏りが減るように、検索結果全体の説明語をまとめて選ぶかどうか(論文にない追加の処理)。
    /// 順位、類似度、貢献の割合、グラフの線は変わらない
    #[serde(default)]
    #[schema(default = false)]
    distinct_keywords: bool,
    /// 線を結ぶときに、類似貢献度だけでなく、クエリ文書によらない通常の類似度との平均を使うかどうか
    /// (論文にない追加の処理)。順位と説明語は変わらない
    #[serde(default)]
    #[schema(default = false)]
    blend_similarity: bool,
    /// 似ている文書を結ぶ線ほど短くするかどうか(論文にない追加の処理)。`KK`と`KKCE`だけで使い、
    /// ほかの配置方法では無視する。`keepAspect`が`false`だと、縦と横の倍率の違いで長さの差が分かりにくくなる
    #[serde(default)]
    #[schema(default = false)]
    weighted_edges: bool,
    /// 文章を話題に分け、話題ごとの検索結果を1件ずつ交互に並べるかどうか(論文にない追加の処理)。
    /// 話題の数は、文章と検索対象から自動で決まる。コレクションで最初に使うときは、準備に数秒かかることがある
    #[serde(default)]
    #[schema(default = false)]
    split_topics: bool,
}

/// 登録するデータ(JSONの場合)。
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
struct CollectionRequest {
    /// 文書の並び。この順番が文書の番号(1から)になる
    documents: Vec<DocumentInput>,
}

/// 登録する1文書。
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
struct DocumentInput {
    /// 文書名。省略すると「3件目」のように順番を名前にする
    #[schema(example = "野球の試合.txt")]
    name: Option<String>,
    /// 本文。改行を含んでよい
    #[schema(example = "昨日の試合は延長戦になった。")]
    text: String,
    /// 分類。コーパス全体の地図の色分けに使う
    #[schema(example = "スポーツ")]
    category: Option<String>,
}

/// コレクションの概要。
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct CollectionSummary {
    name: String,
    /// 文書数
    documents: usize,
    /// 単語の種類
    vocabulary: usize,
    /// 起動時に読み込んだデータ(`default`)で、APIでは変更できない
    read_only: bool,
    /// 今メモリにあるかどうか。`false`なら、次に検索したときに読み込む(文書数によって数秒かかる)
    loaded: bool,
    /// 検証の警告の種類の数
    warnings: usize,
}

/// コレクションの概要と、検証の結果。
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct CollectionDetail {
    name: String,
    read_only: bool,
    /// 登録したときの検証の結果
    #[schema(value_type = Report)]
    report: serde_json::Value,
}

fn default_limit() -> usize {
    100
}

/// 検索の結果。
#[derive(Serialize, ToSchema)]
struct SearchResponse {
    query: Query,
    /// 似ている文書。類似度の高い順に並ぶ。見つからなければ空になる。
    /// `splitTopics`が`true`のときは、話題ごとの検索結果を交互に並べた順になる
    results: Vec<Document>,
    /// 文章を分けた話題。文章に出てくる順に並ぶ。`splitTopics`が`true`のときだけ含む
    #[serde(skip_serializing_if = "Vec::is_empty")]
    topics: Vec<TopicPart>,
}

/// 検索した文章の特徴。
#[derive(Serialize, ToSchema)]
struct Query {
    /// 最も重みの大きい単語。特徴となる単語がなければnull
    keyword: Option<String>,
    /// 重みの大きい単語。大きい順に最大5語
    contributions: Vec<Contribution>,
}

/// 似ている文書。
#[derive(Serialize, ToSchema)]
struct Document {
    /// 文書の番号。検索対象のデータ内の順番(1から始まる)。3ファイル形式では`doc.txt`の行番号
    id: usize,
    /// 順位(1から始まる)。`splitTopics`が`false`なら、類似度の高い順
    rank: usize,
    /// 文書名
    name: String,
    /// 検索した文章との類似度(0より大きく1以下)。`TFIDF`ではコサイン類似度。
    /// 計算方法が違う結果同士の値は比べられない。`topic`があるときは、その話題の範囲との類似度
    similarity: f64,
    /// この文書を見つけた話題の番号(`topics`での順番。1から始まる)。`splitTopics`が`true`のときだけ含む
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    topic: Option<usize>,
    /// 説明語。類似度への貢献が最も大きい単語
    keyword: String,
    /// 類似度への貢献が大きい単語。大きい順に最大5語
    contributions: Vec<Contribution>,
    /// 文書の本文。`includeText`がtrueのときだけ含む
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    text: Option<String>,
}

/// グラフの計算結果。
#[derive(Serialize, ToSchema)]
struct GraphResponse {
    query: QueryNode,
    /// 似ている文書とその座標。類似度の高い順に並ぶ。
    /// `splitTopics`が`true`のときは、話題ごとの検索結果を交互に並べた順になる
    results: Vec<DocumentNode>,
    /// 文章を分けた話題。文章に出てくる順に並ぶ。`splitTopics`が`true`のときだけ含む
    #[serde(skip_serializing_if = "Vec::is_empty")]
    topics: Vec<TopicPart>,
    edges: Vec<Edge>,
    /// 座標`x`の範囲の上限。下限は0
    width: f64,
    /// 座標`y`の範囲の上限。下限は0で、下に向かって増える
    height: f64,
    layout: LayoutType,
    graph: GraphType,
    /// 実際に使った乱数の種。リクエストの`seed`に指定すると同じ配置を再現できる
    seed: u32,
}

#[derive(Serialize, ToSchema)]
struct QueryNode {
    #[serde(flatten)]
    query: Query,
    x: f64,
    y: f64,
}

#[derive(Serialize, ToSchema)]
struct DocumentNode {
    #[serde(flatten)]
    document: Document,
    x: f64,
    y: f64,
}

/// 2つの文書を結ぶ線。
#[derive(Serialize, ToSchema)]
struct Edge {
    /// 文書の番号。0はクエリ文書
    source: usize,
    /// 文書の番号
    target: usize,
    /// 2つの文書の類似貢献度の近さ(0から1)。1に近いほど、同じ単語を理由にクエリ文書と似ている。
    /// `blendSimilarity`が`true`のときは、この値と、クエリ文書によらない通常の類似度との平均
    similarity: f64,
}

#[derive(Serialize, ToSchema)]
struct Health {
    /// 常に`ok`
    status: &'static str,
    /// アプリのバージョン
    version: &'static str,
    /// 検索対象(`default`)の文書数
    documents: usize,
    /// 使える順位の計算方法
    rankings: Vec<Ranking>,
}

/// RFC 9457の形式のエラー。
#[derive(Debug, Serialize, ToSchema)]
pub struct Problem {
    /// 常に`about:blank`。エラーの種類は`code`で区別する
    r#type: &'static str,
    /// ステータスコードの名前
    title: &'static str,
    /// HTTPのステータスコード
    status: u16,
    /// エラーの内容
    detail: String,
    /// エラーの種類。プログラムで処理を分けるときに使う
    code: ProblemCode,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ProblemCode {
    /// JSONとして読み取れない
    InvalidJson,
    /// 項目の不足、項目名の誤り、値の型や範囲の誤り
    InvalidParameter,
    /// 似ている文書がないため、グラフを作れない
    NoSimilarDocuments,
    /// 登録するデータに、検索できない誤りがある(文書が0件、CSVの列の数が合わないなど)
    InvalidData,
    /// 指定したコレクションがない
    CollectionNotFound,
    /// `default`は起動時に読み込んだデータのため、変更できない
    ReadOnlyCollection,
    /// データの登録と削除を許可していない(トークンがないか誤っている、またはトークンを使わない設定でほかのPCから送った)
    WriteNotAllowed,
    /// Content-Typeが`application/json`ではない(登録では、`application/json`でも`text/csv`でもない)
    UnsupportedMediaType,
    /// リクエストが大きすぎる
    PayloadTooLarge,
    /// 許可していないHostヘッダーが付いている
    HostNotAllowed,
    /// URLが誤っている
    NotFound,
    /// このURLでは使えないメソッドを使った
    MethodNotAllowed,
    /// サーバー内部の誤り
    Internal,
}

impl Problem {
    pub fn new(status: StatusCode, code: ProblemCode, detail: impl Into<String>) -> Self {
        Self {
            r#type: "about:blank",
            title: status.canonical_reason().unwrap_or_default(),
            status: status.as_u16(),
            detail: detail.into(),
            code,
        }
    }

    fn invalid(detail: impl Into<String>) -> Self {
        Self::new(StatusCode::UNPROCESSABLE_ENTITY, ProblemCode::InvalidParameter, detail)
    }
}

impl IntoResponse for Problem {
    fn into_response(self) -> Response {
        let status = StatusCode::from_u16(self.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        // 配列で指定したヘッダーは、Jsonが付けるContent-Typeを上書きする
        (status, [(header::CONTENT_TYPE, "application/problem+json; charset=utf-8")], Json(self))
            .into_response()
    }
}

/// 読み取れなかった理由を`Problem`で返すJSONの本文。
struct Body<T>(T);

impl<S: Send + Sync, T: DeserializeOwned> FromRequest<S> for Body<T> {
    type Rejection = Problem;

    async fn from_request(request: Request, state: &S) -> Result<Self, Problem> {
        match Json::from_request(request, state).await {
            Ok(Json(value)) => Ok(Self(value)),
            Err(rejection) => Err(rejection.into()),
        }
    }
}

impl From<JsonRejection> for Problem {
    fn from(rejection: JsonRejection) -> Self {
        let status = rejection.status();
        let text = rejection.body_text();
        // 「概要: 理由」の形なので、位置や項目名が分かる理由の部分を使う
        let reason = text.split_once(": ").map_or(text.as_str(), |(_, reason)| reason);
        match status {
            StatusCode::UNPROCESSABLE_ENTITY => {
                Self::invalid(format!("項目名か値が正しくありません: {reason}"))
            }
            StatusCode::UNSUPPORTED_MEDIA_TYPE => Self::new(
                status,
                ProblemCode::UnsupportedMediaType,
                "Content-Typeにapplication/jsonを指定してください。",
            ),
            StatusCode::PAYLOAD_TOO_LARGE => {
                Self::new(status, ProblemCode::PayloadTooLarge, "リクエストが大きすぎます。上限は8MBです。")
            }
            _ => Self::new(
                status,
                ProblemCode::InvalidJson,
                format!("JSONとして読み取れません。文字コードはUTF-8にしてください: {reason}"),
            ),
        }
    }
}

/// `origins`は、ブラウザで動く別のサイトのうち、利用を許可するもの。
pub fn router(origins: Vec<HeaderValue>) -> Router<Arc<App>> {
    let cors = CorsLayer::new()
        .allow_origin(origins)
        .allow_methods([Method::GET, Method::POST])
        .allow_headers([header::CONTENT_TYPE]);
    Router::new()
        .route("/health", get(health))
        .route("/search", post(search))
        .route("/graph", post(graph))
        .route("/collections", get(list_collections))
        .route(
            "/collections/{name}",
            get(get_collection)
                .put(put_collection)
                .delete(delete_collection)
                .layer(DefaultBodyLimit::max(MAX_UPLOAD_BYTES)),
        )
        .route("/openapi.json", get(openapi))
        .method_not_allowed_fallback(|| async {
            Problem::new(
                StatusCode::METHOD_NOT_ALLOWED,
                ProblemCode::MethodNotAllowed,
                "このURLでは使えないメソッドです。使えるメソッドはAllowヘッダーで確認できます。",
            )
        })
        .fallback(|| async {
            Problem::new(
                StatusCode::NOT_FOUND,
                ProblemCode::NotFound,
                "URLが見つかりません。使えるURLは/api/v1/openapi.jsonで確認できます。",
            )
        })
        .layer(map_response(add_charset))
        .layer(cors)
}

/// 文字コードを明示する。Windows PowerShell 5.1は、明示しないと日本語を正しく読み取れない。
async fn add_charset(mut response: Response) -> Response {
    if let Some(value) = response.headers_mut().get_mut(header::CONTENT_TYPE) {
        if value == "application/json" {
            *value = HeaderValue::from_static("application/json; charset=utf-8");
        }
    }
    response
}

/// 稼働確認
///
/// データの読み込みが終わり、検索できる状態になると応答する。
#[utoipa::path(get, path = "/api/v1/health", responses((status = 200, body = Health)))]
async fn health(State(app): State<Arc<App>>) -> Json<Health> {
    Json(Health {
        status: "ok",
        version: env!("CARGO_PKG_VERSION"),
        documents: app.collections.default().dataset.texts.len(),
        rankings: [Ranking::Tfidf, Ranking::Bm25]
            .into_iter()
            .chain(app.embedding.is_some().then_some(Ranking::Hybrid))
            .collect(),
    })
}

/// 似ている文書の検索
#[utoipa::path(
    post,
    path = "/api/v1/search",
    request_body = SearchRequest,
    responses(
        (status = 200, body = SearchResponse),
        (status = "4XX", body = Problem, content_type = "application/problem+json"),
        (status = "5XX", body = Problem, content_type = "application/problem+json"),
    )
)]
async fn search(
    State(app): State<Arc<App>>,
    Body(request): Body<SearchRequest>,
) -> Result<Json<SearchResponse>, Problem> {
    let collection = collection_or_problem(&app, request.collection.as_deref()).await?;
    run(move || {
        let conditions = Conditions {
            ranking: request.ranking,
            weights: request.weights,
            exclude: None,
            distinct_keywords: request.distinct_keywords,
            blend_similarity: false,
            split_text: request.split_topics.then(|| request.text.clone()),
        };
        let result = find(&app, &collection, &request.text, request.limit, conditions)?;
        let mut hits = result.hits.iter();
        Ok(SearchResponse {
            query: query(hits.next()),
            results: hits
                .enumerate()
                .map(|(i, hit)| document(&collection.dataset, i + 1, hit, request.include_text))
                .collect(),
            topics: app.topic_parts(&result),
        })
    })
    .await
}

/// 検索とネットワーク図の座標の計算
#[utoipa::path(
    post,
    path = "/api/v1/graph",
    request_body = GraphRequest,
    responses(
        (status = 200, body = GraphResponse),
        (status = "4XX", body = Problem, content_type = "application/problem+json"),
        (status = "5XX", body = Problem, content_type = "application/problem+json"),
    )
)]
async fn graph(
    State(app): State<Arc<App>>,
    Body(request): Body<GraphRequest>,
) -> Result<Json<GraphResponse>, Problem> {
    let collection = collection_or_problem(&app, request.collection.as_deref()).await?;
    run(move || {
        let conditions = Conditions {
            ranking: request.ranking,
            weights: request.weights,
            exclude: None,
            distinct_keywords: request.distinct_keywords,
            blend_similarity: request.blend_similarity,
            split_text: request.split_topics.then(|| request.text.clone()),
        };
        let result = find(&app, &collection, &request.text, request.limit, conditions)?;
        if result.hits.len() < 2 {
            return Err(Problem::new(
                StatusCode::UNPROCESSABLE_ENTITY,
                ProblemCode::NoSimilarDocuments,
                "共通する単語を持つ文書がないため、グラフを作れません。",
            ));
        }
        let placement = app.place(
            &result,
            request.graph,
            request.layout,
            Style {
                fit: Fit::new(request.keep_aspect),
                stable: request.stable_layout,
                remove_overlaps: request.remove_overlaps,
                weighted_edges: request.weighted_edges,
            },
            &[],
            request.seed,
        );
        let mut nodes = result.hits.iter().zip(&placement.points);
        let (first, &[x, y]) = nodes.next().expect("2件以上あることを確認済み");
        let edges = placement
            .edges()
            .map(|(i, k, similarity)| Edge {
                source: id(&result.hits[i]),
                target: id(&result.hits[k]),
                // 丸め誤差で1をわずかに超えることがある
                similarity: similarity.min(1.0),
            })
            .collect();
        Ok(GraphResponse {
            query: QueryNode { query: query(Some(first)), x, y },
            results: nodes
                .enumerate()
                .map(|(i, (hit, &[x, y]))| DocumentNode {
                    document: document(&collection.dataset, i + 1, hit, request.include_text),
                    x,
                    y,
                })
                .collect(),
            edges,
            topics: app.topic_parts(&result),
            width: WIDTH,
            height: HEIGHT,
            layout: request.layout,
            graph: request.graph,
            seed: placement.seed,
        })
    })
    .await
}

fn not_found(name: Option<&str>) -> Problem {
    Problem::new(
        StatusCode::NOT_FOUND,
        ProblemCode::CollectionNotFound,
        format!(
            "コレクションが見つかりません: {}。一覧は/api/v1/collectionsで確認できます。",
            name.unwrap_or(collection::DEFAULT)
        ),
    )
}

/// メモリになければ読み込む。
async fn collection_or_problem(app: &Arc<App>, name: Option<&str>) -> Result<Arc<Collection>, Problem> {
    match app.collection_async(name).await {
        Ok(Some(collection)) => Ok(collection),
        Ok(None) => Err(not_found(name)),
        Err(message) => {
            eprintln!("{message}");
            Err(Problem::new(StatusCode::INTERNAL_SERVER_ERROR, ProblemCode::Internal, message))
        }
    }
}

fn summary(summary: Summary) -> CollectionSummary {
    CollectionSummary {
        name: summary.name,
        documents: summary.documents,
        vocabulary: summary.vocabulary,
        read_only: summary.read_only,
        loaded: summary.loaded,
        warnings: summary.warnings,
    }
}

/// コレクションの一覧
///
/// 名前の順に並ぶ。起動時に読み込んだ`default`も含む。
#[utoipa::path(
    get,
    path = "/api/v1/collections",
    responses((status = 200, body = [CollectionSummary]))
)]
async fn list_collections(State(app): State<Arc<App>>) -> Json<Vec<CollectionSummary>> {
    Json(app.collections.list().into_iter().map(summary).collect())
}

/// コレクションの概要と検証の結果
#[utoipa::path(
    get,
    path = "/api/v1/collections/{name}",
    params(("name" = String, Path, description = "コレクションの名前")),
    responses(
        (status = 200, body = CollectionDetail),
        (status = "4XX", body = Problem, content_type = "application/problem+json"),
    )
)]
async fn get_collection(
    State(app): State<Arc<App>>,
    Path(name): Path<String>,
) -> Result<Json<CollectionDetail>, Problem> {
    let summary = app.collections.summary(&name).ok_or_else(|| not_found(Some(&name)))?;
    Ok(Json(CollectionDetail { name, read_only: summary.read_only, report: (*summary.report).clone() }))
}

/// コレクションの登録と置き換え
///
/// 送信したデータを検証して索引を作り、保存先のフォルダに`<name>/documents.csv`として保存する。
/// 同じ名前があれば置き換える。処理中の検索は古いデータで続き、応答を返した後の検索から新しいデータを使う。
/// 文書数によっては数秒かかる(7,368件で約1秒)。
///
/// 本文はJSON(`application/json`)か、CSV(`text/csv`。1行目に`name,text,category`のような見出し)で送る。
/// 上限は64MB。検索はできるが確認した方がよい点は、`report.warnings`に入る。
#[utoipa::path(
    put,
    path = "/api/v1/collections/{name}",
    params((
        "name" = String,
        Path,
        description = "コレクションの名前。英小文字・数字・「-」・「_」の64文字以内で、英小文字か数字で始める。`default`は使えない"
    )),
    request_body(content(
        (CollectionRequest = "application/json"),
        (String = "text/csv", example = "name,text,category\n野球の試合,昨日の試合は延長戦になった。,スポーツ\n")
    )),
    security((), ("writeToken" = [])),
    responses(
        (status = 201, description = "新しく登録した", body = CollectionDetail),
        (status = 200, description = "同じ名前のコレクションを置き換えた", body = CollectionDetail),
        (status = "4XX", body = Problem, content_type = "application/problem+json"),
        (status = "5XX", body = Problem, content_type = "application/problem+json"),
    )
)]
async fn put_collection(
    State(app): State<Arc<App>>,
    Path(name): Path<String>,
    _writer: Writer,
    headers: HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> Result<(StatusCode, Json<CollectionDetail>), Problem> {
    // 重い処理の前に、名前と保存先を確かめる
    if name == collection::DEFAULT {
        return Err(refused(Refused::ReadOnly));
    }
    collection::check_name(&name).map_err(|m| refused(Refused::InvalidName(m)))?;
    if app.collections.store().is_none() {
        return Err(refused(Refused::NoStore));
    }
    let content_type = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let is_json = content_type.starts_with("application/json");
    if !is_json && !content_type.starts_with("text/csv") {
        return Err(Problem::new(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            ProblemCode::UnsupportedMediaType,
            "Content-Typeにapplication/jsonかtext/csvを指定してください。",
        ));
    }
    let body = body.map_err(|rejection| {
        if rejection.status() == StatusCode::PAYLOAD_TOO_LARGE {
            Problem::new(
                StatusCode::PAYLOAD_TOO_LARGE,
                ProblemCode::PayloadTooLarge,
                format!("リクエストが大きすぎます。登録の上限は{}MBです。", MAX_UPLOAD_BYTES / 1024 / 1024),
            )
        } else {
            Problem::new(rejection.status(), ProblemCode::InvalidJson, rejection.body_text())
        }
    })?;
    let Json((status, detail)) = run(move || {
        let start = Instant::now();
        let invalid_data = |message: String| {
            Problem::new(StatusCode::UNPROCESSABLE_ENTITY, ProblemCode::InvalidData, message)
        };
        let source = if is_json {
            let request: CollectionRequest = serde_json::from_slice(&body).map_err(|e| {
                if e.is_data() {
                    Problem::invalid(format!("項目名か値が正しくありません: {e}"))
                } else {
                    Problem::new(
                        StatusCode::BAD_REQUEST,
                        ProblemCode::InvalidJson,
                        format!("JSONとして読み取れません。文字コードはUTF-8にしてください: {e}"),
                    )
                }
            })?;
            let documents = request
                .documents
                .into_iter()
                .map(|d| dataset::Document { name: d.name, text: d.text, category: d.category })
                .collect();
            dataset::from_documents(documents)
        } else {
            let label = "送信したCSV";
            let (text, is_shift_jis) = dataset::decode(&body).map_err(|line| {
                invalid_data(format!(
                    "{label}の{line}行目に、文字コードがUTF-8ではない文字があります。\
                     Shift_JISとしても読めないため、UTF-8にしてください。"
                ))
            })?;
            let shift_jis = if is_shift_jis { vec![label.to_owned()] } else { Vec::new() };
            dataset::parse_csv(&text, std::path::Path::new(label), shift_jis).map_err(invalid_data)?
        };
        let dataset = Dataset::build(source, start, &app.tokenizer).map_err(invalid_data)?;
        let report = serde_json::to_value(&dataset.report).unwrap_or_default();
        let status = match app.collections.save(&name, dataset).map_err(refused)? {
            Saved::Created => StatusCode::CREATED,
            Saved::Replaced => StatusCode::OK,
        };
        Ok((status, CollectionDetail { name, read_only: false, report }))
    })
    .await?;
    Ok((status, Json(detail)))
}

/// コレクションの削除
///
/// 保存先のフォルダからも削除する。`default`は削除できない。
#[utoipa::path(
    delete,
    path = "/api/v1/collections/{name}",
    params(("name" = String, Path, description = "コレクションの名前")),
    security((), ("writeToken" = [])),
    responses(
        (status = 204, description = "削除した"),
        (status = "4XX", body = Problem, content_type = "application/problem+json"),
        (status = "5XX", body = Problem, content_type = "application/problem+json"),
    )
)]
async fn delete_collection(
    State(app): State<Arc<App>>,
    Path(name): Path<String>,
    _writer: Writer,
) -> Result<StatusCode, Problem> {
    tokio::task::spawn_blocking(move || app.collections.delete(&name))
        .await
        .map_err(|error| {
            eprintln!("削除が異常終了しました: {error}");
            Problem::new(StatusCode::INTERNAL_SERVER_ERROR, ProblemCode::Internal, "削除が異常終了しました。")
        })?
        .map_err(refused)?;
    Ok(StatusCode::NO_CONTENT)
}

fn refused(reason: Refused) -> Problem {
    match reason {
        Refused::InvalidName(message) => Problem::invalid(message),
        Refused::ReadOnly => Problem::new(
            StatusCode::CONFLICT,
            ProblemCode::ReadOnlyCollection,
            "defaultは起動時に--dataで読み込んだデータのため、APIでは変更できません。別の名前で登録してください。",
        ),
        Refused::NoStore => Problem::new(
            StatusCode::FORBIDDEN,
            ProblemCode::WriteNotAllowed,
            "保存先のフォルダがないため、登録できません。",
        ),
        Refused::NotFound => Problem::new(
            StatusCode::NOT_FOUND,
            ProblemCode::CollectionNotFound,
            "コレクションが見つかりません。一覧は/api/v1/collectionsで確認できます。",
        ),
        Refused::Failed(message) => {
            eprintln!("{message}");
            Problem::new(StatusCode::INTERNAL_SERVER_ERROR, ProblemCode::Internal, message)
        }
    }
}

/// データの登録と削除を許可されたリクエスト。
///
/// 起動時に`--write-token`でトークンを指定した場合は、どのPCからでも、そのトークンを
/// `Authorization: Bearer <トークン>`で送ったリクエストだけを許可する。同じPCからでも求めるのは、
/// 同じPCで動くリバースプロキシを通ると、ほかのPCからの接続もこのPCからに見えるため。
/// 指定していなければ、サーバーと同じPCからのリクエストだけを許可する。
/// ブラウザで動く別のサイトからは、`--allow-origin`で許可していても登録と削除はできない
/// (CORSでPUTとDELETEを許可していないため)。
pub struct Writer;

impl FromRequestParts<Arc<App>> for Writer {
    type Rejection = Problem;

    async fn from_request_parts(parts: &mut Parts, app: &Arc<App>) -> Result<Self, Problem> {
        let given = parts
            .headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "));
        let local = parts
            .extensions
            .get::<ConnectInfo<SocketAddr>>()
            .is_some_and(|ConnectInfo(address)| is_loopback(address.ip()));
        let deny = |detail: &str| {
            Err(Problem::new(StatusCode::FORBIDDEN, ProblemCode::WriteNotAllowed, detail))
        };
        match (&app.write_token, given) {
            (Some(expected), Some(given)) if same(expected.as_bytes(), given.as_bytes()) => Ok(Self),
            (_, Some(_)) => deny("トークンが正しくありません。"),
            (Some(_), None) => {
                deny("登録・削除するには、Authorization: Bearer <トークン>を付けてください。")
            }
            (None, None) if local => Ok(Self),
            (None, None) => deny(
                "このPC以外からは登録・削除できません。許可する場合は、--write-tokenでトークンを指定して起動してください。",
            ),
        }
    }
}

/// IPv4のアドレスをIPv6の形式で表した場合(`::ffff:127.0.0.1`)も含めて、自分自身かどうかを調べる。
fn is_loopback(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(v4) => v4.is_loopback(),
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(v6.is_loopback(), |v4| v4.is_loopback()),
    }
}

/// 一致するまでの時間からトークンを推測されないように、すべてのバイトを比べる。
fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// このAPIの仕様書
#[utoipa::path(
    get,
    path = "/api/v1/openapi.json",
    responses((status = 200, description = "OpenAPI 3.1の仕様書", body = serde_json::Value))
)]
async fn openapi() -> Json<utoipa::openapi::OpenApi> {
    Json(Specification::openapi())
}

/// 時間のかかる計算を専用のスレッドで実行する。
async fn run<T, F>(work: F) -> Result<Json<T>, Problem>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, Problem> + Send + 'static,
{
    tokio::task::spawn_blocking(work).await.map_or_else(
        |error| {
            eprintln!("処理が異常終了しました: {error}");
            Err(Problem::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                ProblemCode::Internal,
                "処理が異常終了しました。",
            ))
        },
        |result| result.map(Json),
    )
}

/// クエリ文書を先頭に含む検索結果を返す。
fn find(
    app: &App,
    collection: &Collection,
    text: &str,
    limit: usize,
    conditions: Conditions,
) -> Result<SearchResult, Problem> {
    if text.trim().is_empty() {
        return Err(Problem::invalid("textに文章を指定してください。"));
    }
    if !(1..=MAX_LIMIT).contains(&limit) {
        return Err(Problem::invalid(format!("limitは1から{MAX_LIMIT}までにしてください: {limit}")));
    }
    let words = app.tokenizer.wakachi(text).map_err(Problem::invalid)?;
    app.search(collection, &words, limit + 1, conditions).map_err(Problem::invalid)
}

fn query(hit: Option<&Hit>) -> Query {
    Query {
        keyword: hit.map(|hit| hit.keyword.clone()),
        contributions: hit.map(Contribution::list).unwrap_or_default(),
    }
}

fn document(dataset: &Dataset, rank: usize, hit: &Hit, include_text: bool) -> Document {
    let line = hit.document.expect("クエリ文書は先頭だけにある");
    Document {
        id: id(hit),
        rank,
        name: dataset.names[line].clone(),
        // 丸め誤差で1をわずかに超えることがある
        similarity: hit.similarity.min(1.0),
        topic: hit.topic.map(|topic| topic + 1),
        keyword: hit.keyword.clone(),
        contributions: Contribution::list(hit),
        text: include_text.then(|| dataset.texts[line].clone()),
    }
}

fn id(hit: &Hit) -> usize {
    hit.document.map_or(QUERY_ID, |line| line + 1)
}
