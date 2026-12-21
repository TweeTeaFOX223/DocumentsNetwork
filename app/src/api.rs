//! 外部アプリ向けのAPI(`/api/v1`)。仕様書は`/api/v1/openapi.json`で返す。

use std::sync::Arc;

use axum::extract::rejection::JsonRejection;
use axum::extract::{FromRequest, Request, State};
use axum::http::{header, HeaderValue, Method, StatusCode};
use axum::middleware::map_response;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use tower_http::cors::CorsLayer;
use utoipa::{OpenApi, ToSchema};

use crate::graph::GraphType;
use crate::layout::{LayoutType, HEIGHT, WIDTH};
use crate::search::{cosine, Hit, SearchResult};
use crate::server::{App, Contribution};

/// 返す文書数の上限
const MAX_LIMIT: usize = 1000;
/// グラフの`edges`で、クエリ文書を表すid
const QUERY_ID: usize = 0;

#[derive(OpenApi)]
#[openapi(
    info(
        title = "DocumentsNetwork API",
        description = "類似貢献度に基づいて、文章に似ている文書を検索し、ネットワーク図の座標を計算するAPI。\n\n\
                       エラーはRFC 9457の形式(application/problem+json)で返す。",
        license(name = "MIT", identifier = "MIT")
    ),
    paths(health, search, graph, openapi)
)]
struct Specification;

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
}

fn default_limit() -> usize {
    100
}

/// 検索の結果。
#[derive(Serialize, ToSchema)]
struct SearchResponse {
    query: Query,
    /// 似ている文書。類似度の高い順に並ぶ。見つからなければ空になる
    results: Vec<Document>,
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
    /// 類似度の順位(1から始まる)
    rank: usize,
    /// 文書名
    name: String,
    /// 検索した文章とのコサイン類似度(0より大きく1以下)
    similarity: f64,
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
    /// 似ている文書とその座標。類似度の高い順に並ぶ
    results: Vec<DocumentNode>,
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
    /// 2つの文書の類似貢献度の近さ(0から1)。1に近いほど、同じ単語を理由にクエリ文書と似ている
    similarity: f64,
}

#[derive(Serialize, ToSchema)]
struct Health {
    /// 常に`ok`
    status: &'static str,
    /// アプリのバージョン
    version: &'static str,
    /// 検索対象の文書数
    documents: usize,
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
    /// Content-Typeが`application/json`ではない
    UnsupportedMediaType,
    /// リクエストが大きすぎる
    PayloadTooLarge,
    /// 許可していないHostヘッダーが付いている
    HostNotAllowed,
    /// URLが誤っている
    NotFound,
    /// GETとPOSTを取り違えている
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
        documents: app.dataset.texts.len(),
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
    run(move || {
        let result = find(&app, &request.text, request.limit)?;
        let mut hits = result.hits.iter();
        Ok(SearchResponse {
            query: query(hits.next()),
            results: hits
                .enumerate()
                .map(|(i, hit)| document(&app, i + 1, hit, request.include_text))
                .collect(),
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
    run(move || {
        let result = find(&app, &request.text, request.limit)?;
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
            request.seed,
            request.remove_overlaps,
        );
        let mut nodes = result.hits.iter().zip(&placement.points);
        let (first, &[x, y]) = nodes.next().expect("2件以上あることを確認済み");
        let edges = placement
            .edges()
            .map(|(i, k)| Edge {
                source: id(&result.hits[i]),
                target: id(&result.hits[k]),
                // 丸め誤差で1をわずかに超えることがある
                similarity: cosine(&result.hits[i].contribution, &result.hits[k].contribution)
                    .min(1.0),
            })
            .collect();
        Ok(GraphResponse {
            query: QueryNode { query: query(Some(first)), x, y },
            results: nodes
                .enumerate()
                .map(|(i, (hit, &[x, y]))| DocumentNode {
                    document: document(&app, i + 1, hit, request.include_text),
                    x,
                    y,
                })
                .collect(),
            edges,
            width: WIDTH,
            height: HEIGHT,
            layout: request.layout,
            graph: request.graph,
            seed: placement.seed,
        })
    })
    .await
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
fn find(app: &App, text: &str, limit: usize) -> Result<SearchResult, Problem> {
    if text.trim().is_empty() {
        return Err(Problem::invalid("textに文章を指定してください。"));
    }
    if !(1..=MAX_LIMIT).contains(&limit) {
        return Err(Problem::invalid(format!("limitは1から{MAX_LIMIT}までにしてください: {limit}")));
    }
    let words = app.tokenizer.wakachi(text).map_err(Problem::invalid)?;
    Ok(app.dataset.index.search(&words, limit + 1))
}

fn query(hit: Option<&Hit>) -> Query {
    Query {
        keyword: hit.map(|hit| hit.keyword.clone()),
        contributions: hit.map(Contribution::list).unwrap_or_default(),
    }
}

fn document(app: &App, rank: usize, hit: &Hit, include_text: bool) -> Document {
    let line = hit.document.expect("クエリ文書は先頭だけにある");
    Document {
        id: id(hit),
        rank,
        name: app.dataset.names[line].clone(),
        // 丸め誤差で1をわずかに超えることがある
        similarity: hit.similarity.min(1.0),
        keyword: hit.keyword.clone(),
        contributions: Contribution::list(hit),
        text: include_text.then(|| app.dataset.texts[line].clone()),
    }
}

fn id(hit: &Hit) -> usize {
    hit.document.map_or(QUERY_ID, |line| line + 1)
}
