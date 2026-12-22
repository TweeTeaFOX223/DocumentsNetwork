use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::sync::Arc;

use axum::http::uri::{Authority, Uri};
use axum::http::HeaderValue;
use clap::{Parser, Subcommand};
use documents_network::collection;
use documents_network::dataset::Dataset;
use documents_network::validation::thousands;
use documents_network::samples::{self, Samples};
use documents_network::semantic::Embedding;
use documents_network::server::{router, Access, App};
use documents_network::tokenizer::Tokenizer;

/// 類似貢献度に基づく文書検索結果の可視化分析ツール
#[derive(Parser)]
#[command(version)]
struct Args {
    #[command(subcommand)]
    command: Option<Action>,
    /// 検索対象のデータを置いたフォルダ、または.csvのファイル。
    /// 省略時は、現在のフォルダ、実行ファイルのある場所の順に0_dataを探す
    #[arg(long, global = true)]
    data: Option<PathBuf>,
    /// APIで登録したデータを保存するフォルダ。省略時は、--dataのフォルダと同じ場所の0_collections
    /// (0_collectionsの中のデータを--dataに指定したときは、その0_collections)
    #[arg(long, value_name = "DIR")]
    store: Option<PathBuf>,
    /// APIでデータを登録・削除するときに必要なトークン。指定すると、このPCからでも必要になる。
    /// 指定しないか空なら、このPCからだけ、トークンなしで登録・削除できる
    #[arg(long, value_name = "TOKEN", env = "DOCUMENTS_NETWORK_WRITE_TOKEN", hide_env_values = true)]
    write_token: Option<String>,
    /// 同時にメモリに置く、APIで登録したデータの数(--dataのデータは数えない)。
    /// 超えたら、最も長く使われていないものをメモリから外し、次に使うときに読み込み直す
    #[arg(long, value_name = "N", default_value_t = collection::DEFAULT_MAX_LOADED as u64,
          value_parser = clap::value_parser!(u64).range(1..))]
    max_loaded: u64,
    /// 意味の近さも使う検索(論文外)のモデルを置いたフォルダ。
    /// static-embedding-japaneseのtokenizer.jsonとmodel.safetensorsを置く
    #[arg(long, value_name = "DIR")]
    embedding: Option<PathBuf>,
    /// 公開されている4つのデータ(官公庁のFAQ、英語の議論文、日本語の論文、英語の報告書。合計約65MB)を、
    /// 起動後に配布元からダウンロードし、検索対象に加える。すでに登録してあれば、ダウンロードしない
    #[arg(long, overrides_with = "samples")]
    samples: bool,
    /// 待ち受けるアドレス。ほかのPCからも使う場合は0.0.0.0を指定する
    #[arg(long, default_value = "127.0.0.1")]
    host: String,
    /// 待ち受けるポート番号
    #[arg(long, default_value_t = 3000)]
    port: u16,
    /// グラフの初期配置に使う乱数の種。指定すると、毎回同じ配置になる
    #[arg(long)]
    seed: Option<u32>,
    /// 起動時にブラウザを開かない
    #[arg(long)]
    no_open: bool,
    /// IPアドレスとlocalhostのほかに、URLのホスト名として許可する名前(例: my-pc)。
    /// 複数ある場合は繰り返し指定する
    #[arg(long, value_name = "HOST", value_parser = parse_host)]
    allow_host: Vec<String>,
    /// 外部アプリ向けのAPI(/api/v1)を、ブラウザから呼び出せるようにするサイト
    /// (例: https://example.com)。複数ある場合は繰り返し指定する
    #[arg(long, value_name = "ORIGIN", value_parser = parse_origin)]
    allow_origin: Vec<HeaderValue>,
}

#[derive(Subcommand)]
enum Action {
    /// サーバーを起動せずに、データを読み込んで検証する。
    /// 終了コードは、問題がなければ0、エラー(引数の誤りを含む)があれば1、--strictで警告があれば2
    Check {
        /// 警告も失敗として扱う(終了コード2)
        #[arg(long)]
        strict: bool,
        /// 検証の結果をJSONで保存するファイル
        #[arg(long, value_name = "FILE")]
        report: Option<PathBuf>,
    },
}

fn parse_host(value: &str) -> Result<String, String> {
    match value.parse::<Authority>() {
        Ok(authority) if authority.host() == value => Ok(value.to_owned()),
        _ => Err("http://やポート番号を付けずに、ホスト名だけを指定してください".to_owned()),
    }
}

fn parse_origin(value: &str) -> Result<HeaderValue, String> {
    let value = value.to_ascii_lowercase();
    let is_origin = value.parse::<Uri>().is_ok_and(|uri| {
        // パスや末尾の「/」が付いていると、ブラウザが送る値と一致しない
        matches!(uri.scheme_str(), Some(scheme @ ("http" | "https"))
            if uri.authority().is_some_and(|a| value == format!("{scheme}://{a}")))
    });
    is_origin
        .then(|| HeaderValue::from_str(&value).ok())
        .flatten()
        .ok_or_else(|| "https://example.comのように、パスと末尾の「/」を付けずに指定してください".to_owned())
}

#[tokio::main]
async fn main() -> ExitCode {
    let mut args = match Args::try_parse() {
        Ok(args) => args,
        Err(error) => {
            let _ = error.print();
            // 引数の誤りは、clapの既定では2になり、checkコマンドの--strictの警告と区別できない
            return if error.use_stderr() { ExitCode::FAILURE } else { ExitCode::SUCCESS };
        }
    };
    if let Some(Action::Check { strict, report }) = args.command.take() {
        let directory = args.data.unwrap_or_else(default_data_directory);
        return check(&directory, strict, report.as_deref());
    }
    match run(args).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("エラー: {message}");
            wait_if_double_clicked();
            ExitCode::FAILURE
        }
    }
}

async fn run(args: Args) -> Result<(), String> {
    let address = format!("{}:{}", args.host, args.port);
    let listener = tokio::net::TcpListener::bind(&address).await.map_err(|e| {
        format!(
            "{address}で待ち受けできません: {e}\n\
             すでに起動している場合は終了するか、--portで別の番号を指定してください。"
        )
    })?;

    let directory = args.data.unwrap_or_else(default_data_directory);
    println!("データを読み込んでいます: {}", directory.display());
    let tokenizer = Tokenizer::new()?;
    let dataset = Dataset::load(&directory, &tokenizer)?;
    print!("{}", dataset.report);
    if !dataset.report.warnings.is_empty() {
        println!("警告があっても検索はできます。警告の一覧は、画面右上の「データ」からも確認できます。");
    }

    let embedding = args.embedding.as_deref().map(Embedding::load).transpose()?;
    if embedding.is_some() {
        println!("意味のモデルを読み込みました。検索方法で「BM25＋意味」を選べます。");
    }

    let store = args.store.unwrap_or_else(|| default_store(&directory));
    let mut app = App::new(dataset, tokenizer, args.seed);
    app.collections.set_max_loaded(usize::try_from(args.max_loaded).unwrap_or(usize::MAX));
    for problem in app.collections.open_store(store.clone(), &app.tokenizer) {
        eprintln!("警告: {problem}");
    }
    let stored: Vec<String> = app
        .collections
        .list()
        .iter()
        .filter(|c| !c.read_only)
        .map(|c| format!("{}({}件)", c.name, thousands(c.documents)))
        .collect();
    println!("APIで登録したデータの保存先: {}", store.display());
    if !stored.is_empty() {
        println!("APIで登録したデータ: {}", stored.join("、"));
        println!(
            "登録したデータは、使われたときに読み込みます(メモリに置くのは最大{}個)。",
            app.collections.max_loaded()
        );
    }
    app.embedding = embedding;
    app.write_token = args.write_token.filter(|token| !token.trim().is_empty());
    if app.write_token.is_some() {
        println!("APIでのデータの登録・削除には、このPCからでもトークンが必要です。");
    }

    if args.samples {
        app.samples = Samples::new(samples::samples());
    }
    let app = Arc::new(app);
    samples::start(app.clone());

    let url = format!("http://localhost:{}/", args.port);
    println!("起動しました。次のURLを開いてください: {url}");
    println!("終了するには、Ctrl+Cを押すか、このウィンドウを閉じてください。");
    if !args.no_open {
        open_browser(&url);
    }
    let access = Access { hosts: args.allow_host, origins: args.allow_origin };
    // 登録と削除の許可に、接続元のアドレスを使う
    let service = router(app, access).into_make_service_with_connect_info::<SocketAddr>();
    axum::serve(listener, service).await.map_err(|e| e.to_string())
}

/// `check`コマンド。結果を表示し、`report`があればJSONでも保存する。
fn check(directory: &Path, strict: bool, report: Option<&Path>) -> ExitCode {
    println!("データを検証しています: {}", directory.display());
    let result = Tokenizer::new().and_then(|tokenizer| Dataset::load(directory, &tokenizer));
    let (code, json) = match &result {
        Ok(dataset) => {
            print!("{}", dataset.report);
            let failed = strict && !dataset.report.warnings.is_empty();
            println!(
                "{}",
                match (dataset.report.warnings.is_empty(), failed) {
                    (true, _) => "結果: 問題はありません。",
                    (false, false) => "結果: 警告がありますが、検索はできます。",
                    (false, true) => "結果: 警告があります(--strictのため失敗として扱います)。",
                }
            );
            let json = serde_json::json!({ "ok": !failed, "error": null, "report": dataset.report });
            (if failed { 2 } else { 0 }, json)
        }
        Err(message) => {
            eprintln!("エラー: {message}");
            println!("結果: このデータは読み込めません。");
            (1, serde_json::json!({ "ok": false, "error": message, "report": null }))
        }
    };
    if let Some(path) = report {
        let text = serde_json::to_string_pretty(&json).unwrap_or_default();
        if let Err(e) = std::fs::write(path, text + "\n") {
            eprintln!("エラー: {}に保存できません: {e}", path.display());
            return ExitCode::FAILURE;
        }
        println!("検証の結果を保存しました: {}", path.display());
    }
    ExitCode::from(code)
}

/// `--data`のフォルダ(ファイルなら、それを置いたフォルダ)と同じ場所の`0_collections`。
fn default_store(data: &Path) -> PathBuf {
    store_beside(if data.is_file() { data.parent().unwrap_or(Path::new("")) } else { data })
}

fn store_beside(folder: &Path) -> PathBuf {
    const STORE: &str = "0_collections";
    let parent = match folder.file_name() {
        Some(_) => folder.parent().unwrap_or(Path::new("")).to_owned(),
        // 「.」「..」や空のパスでは、parent()が1つ上のフォルダにならない
        None => folder.join(".."),
    };
    // 登録したデータを--dataに指定した場合は、保存先の中に別の保存先を作らない
    if parent.ends_with(STORE) { parent } else { parent.join(STORE) }
}

fn default_data_directory() -> PathBuf {
    let current = PathBuf::from("0_data");
    if current.is_dir() {
        return current;
    }
    std::env::current_exe()
        .ok()
        .and_then(|exe| Some(exe.parent()?.join("0_data")))
        .filter(|path| path.is_dir())
        .unwrap_or(current)
}

/// 既定のブラウザで開く。失敗しても、表示したURLから利用できるため続行する。
fn open_browser(url: &str) {
    let command = if cfg!(windows) {
        Command::new("cmd").args(["/c", "start", "", url]).spawn()
    } else if cfg!(target_os = "macos") {
        Command::new("open").arg(url).spawn()
    } else {
        Command::new("xdg-open").arg(url).spawn()
    };
    if command.is_err() {
        println!("ブラウザを自動で開けませんでした。");
    }
}

/// ダブルクリックで起動した場合に、エラーを読む前にウィンドウが閉じるのを防ぐ。
#[cfg(windows)]
fn wait_if_double_clicked() {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetConsoleProcessList(list: *mut u32, count: u32) -> u32;
    }
    let mut processes = [0; 2];
    // SAFETY: 配列の要素数を正しく渡しており、書き込みは配列の範囲に収まる
    let attached = unsafe { GetConsoleProcessList(processes.as_mut_ptr(), 2) };
    // コンソールを使うプロセスが自分だけなら、エクスプローラーから起動されている
    if attached == 1 {
        eprintln!("Enterキーを押すと終了します。");
        let _ = std::io::stdin().read_line(&mut String::new());
    }
}

#[cfg(not(windows))]
fn wait_if_double_clicked() {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 保存先は検索対象のフォルダの隣になる() {
        for (folder, store) in [
            ("0_data", "0_collections"),
            ("../0_data", "../0_collections"),
            ("/data", "/0_collections"),
            (".", "./../0_collections"),
            ("..", "../../0_collections"),
            ("", "../0_collections"),
            ("0_collections/news", "0_collections"),
        ] {
            assert_eq!(store_beside(Path::new(folder)), Path::new(store), "{folder}");
        }
    }
}
