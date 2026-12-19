use std::path::PathBuf;
use std::process::{Command, ExitCode};
use std::sync::Arc;

use clap::Parser;
use documents_network::dataset::Dataset;
use documents_network::server::{router, App};
use documents_network::tokenizer::Tokenizer;

/// 類似貢献度に基づく文書検索結果の可視化分析ツール
#[derive(Parser)]
#[command(version)]
struct Args {
    /// 検索対象のデータ(uid.txt / doc.txt / wakachi.txt)を置いたディレクトリ。
    /// 省略時は、現在のディレクトリ、実行ファイルのある場所の順に0_dataを探す
    #[arg(long)]
    data: Option<PathBuf>,
    /// 待ち受けるアドレス。他のPCからも使う場合は0.0.0.0を指定する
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
}

#[tokio::main]
async fn main() -> ExitCode {
    match run(Args::parse()).await {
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
    if dataset.generated {
        println!("wakachi.txtがないため、doc.txtから分かち書きを生成しました。");
    }
    println!("文書数: {}、単語の種類: {}", dataset.index.len(), dataset.index.vocabulary());

    let url = format!("http://localhost:{}/", args.port);
    println!("起動しました。次のURLを開いてください: {url}");
    println!("終了するには、Ctrl+Cを押すか、このウィンドウを閉じてください。");
    if !args.no_open {
        open_browser(&url);
    }
    let app = Arc::new(App { dataset, tokenizer, seed: args.seed });
    axum::serve(listener, router(app)).await.map_err(|e| e.to_string())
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
