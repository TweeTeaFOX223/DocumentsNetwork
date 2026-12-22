//! 実験で使ったデータの自動取得(`--samples`)。
//!
//! 「論文から現在までの手法研究の進捗」の6章以降で使ったデータのうち2つを、配布元からダウンロードし、
//! コレクションとして登録する。同じ名前のコレクションがあれば、何もしない。
//! 画面を待たせないように、サーバーの起動と並行して行う。失敗しても、ほかの機能には影響しない。
//!
//! 送るのはファイルの取得要求だけで、入力した文章や文書は送らない。

use std::io::{Cursor, Read};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::collection::Refused;
use crate::dataset::{self, Dataset, Document};
use crate::server::App;

/// 配布ファイルの形式。
#[derive(Clone, Copy, Debug)]
pub enum Format {
    /// 質問と回答のJSON Lines
    JaGovFaqs,
    /// BEIRで配布されているArguAnaのzip
    ArguAna,
}

/// 取得するデータ1つ。
#[derive(Clone, Debug)]
pub struct Sample {
    /// コレクションの名前
    pub name: &'static str,
    /// 画面に表示する名前
    pub title: &'static str,
    /// 配布元の説明のページ
    pub page: &'static str,
    pub license: &'static str,
    pub url: String,
    pub bytes: u64,
    /// 実験で使ったファイルのSHA-256。違う内容なら登録しない
    pub sha256: String,
    pub format: Format,
}

pub fn samples() -> Vec<Sample> {
    vec![
        Sample {
            name: "faq",
            title: "官公庁のFAQ（日本語）",
            page: "https://huggingface.co/datasets/matsuxr/JaGovFaqs-22k",
            license: "CC BY 4.0（各回答の著作権者は、分類に表示する官公庁）",
            url: "https://huggingface.co/datasets/matsuxr/JaGovFaqs-22k/resolve/\
                  a9fd35ae0f7d984cef7c054cfa6ae68bc7b5d354/data.jsonl"
                .to_owned(),
            bytes: 20_855_829,
            sha256: "6c0b62f05ebac1c6130612f61d5d7d461ea75a276ecd04bb276b775043b2a4ca".to_owned(),
            format: Format::JaGovFaqs,
        },
        Sample {
            name: "arguana",
            title: "賛否の議論文（英語）",
            page: "https://doi.org/10.5281/zenodo.3973258",
            license: "元のデータはCC BY 4.0、取得するBEIR版の表示はCC BY-SA 4.0",
            url: "https://public.ukp.informatik.tu-darmstadt.de/thakur/BEIR/datasets/arguana.zip".to_owned(),
            bytes: 3_773_617,
            sha256: "cfdf79adce27a401b3cd3ea267903134dbfab2c6afeb95d7fe5724a00bf7557b".to_owned(),
            format: Format::ArguAna,
        },
    ]
}

/// 取得の状態。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum State {
    Waiting,
    Downloading,
    /// 索引を作り、保存している
    Registering,
    Ready,
    Failed,
}

/// 画面に表示する、データ1つの状態。
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    pub name: &'static str,
    pub title: &'static str,
    pub page: &'static str,
    pub license: &'static str,
    pub state: State,
    pub received: u64,
    pub bytes: u64,
    /// 失敗した理由
    pub message: Option<String>,
}

struct Item {
    sample: Sample,
    received: AtomicU64,
    state: Mutex<(State, Option<String>)>,
}

impl Item {
    fn set(&self, state: State, message: Option<String>) {
        *self.state.lock().unwrap_or_else(|e| e.into_inner()) = (state, message);
    }
}

/// 起動時に取得するデータの一覧。`--samples`を付けなければ空。
#[derive(Default)]
pub struct Samples(Vec<Item>);

impl Samples {
    pub fn new(samples: Vec<Sample>) -> Self {
        let item = |sample| Item {
            sample,
            received: AtomicU64::new(0),
            state: Mutex::new((State::Waiting, None)),
        };
        Self(samples.into_iter().map(item).collect())
    }

    pub fn progress(&self) -> Vec<Progress> {
        let progress = |item: &Item| {
            let (state, message) = item.state.lock().unwrap_or_else(|e| e.into_inner()).clone();
            Progress {
                name: item.sample.name,
                title: item.sample.title,
                page: item.sample.page,
                license: item.sample.license,
                state,
                received: item.received.load(Ordering::Relaxed),
                bytes: item.sample.bytes,
                message,
            }
        };
        self.0.iter().map(progress).collect()
    }
}

/// `app.samples`のうち、まだ登録していないものを取得して登録する。終わるまで戻らない。
pub fn fetch(app: &App) {
    for item in &app.samples.0 {
        let Sample { name, title, .. } = item.sample;
        if app.collections.summary(name).is_some() {
            item.set(State::Ready, None);
            continue;
        }
        println!("実験用のデータを取得しています: {title}(約{}MB)", item.sample.bytes.div_ceil(1_000_000));
        match register(app, item) {
            Ok(documents) => {
                item.set(State::Ready, None);
                println!("実験用のデータを登録しました: {title}({}件)", crate::validation::thousands(documents));
            }
            Err(message) => {
                eprintln!("警告: 実験用のデータ「{title}」を登録できませんでした。{message} 次に起動したときに、もう一度取得します。");
                item.set(State::Failed, Some(message));
            }
        }
    }
}

fn register(app: &App, item: &Item) -> Result<usize, String> {
    let sample = &item.sample;
    item.set(State::Downloading, None);
    let body = download(&sample.url, sample.bytes, &item.received)?;
    verify(&body, sample)?;
    item.set(State::Registering, None);
    let start = Instant::now();
    let source = dataset::from_documents(parse(&body, sample.format)?);
    let dataset = Dataset::build(source, start, &app.tokenizer)?;
    let documents = dataset.texts.len();
    // 取得している間に、同じ名前で別のデータが登録されていたら、置き換えない
    if app.collections.summary(sample.name).is_some() {
        return Ok(documents);
    }
    app.collections.save(sample.name, dataset).map_err(|refused| match refused {
        Refused::Failed(message) | Refused::InvalidName(message) => message,
        Refused::NoStore => "保存先のフォルダがありません。".to_owned(),
        other => format!("登録できません({other:?})。"),
    })?;
    Ok(documents)
}

/// `bytes`を超える分は読まない。大きさが違うファイルは、[`verify`]で見つかる。
fn download(url: &str, bytes: u64, received: &AtomicU64) -> Result<Vec<u8>, String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        .timeout_global(Some(Duration::from_secs(15 * 60)))
        .build()
        .into();
    let failed = |e: &dyn std::fmt::Display| format!("配布元からダウンロードできません: {e}。");
    let response = agent.get(url).call().map_err(|e| failed(&e))?;
    let mut reader = response.into_body().into_reader().take(bytes + 1);
    let mut body = Vec::with_capacity(usize::try_from(bytes).unwrap_or(0));
    let mut buffer = vec![0; 64 * 1024];
    loop {
        let read = reader.read(&mut buffer).map_err(|e| failed(&e))?;
        if read == 0 {
            return Ok(body);
        }
        body.extend_from_slice(&buffer[..read]);
        received.store(body.len() as u64, Ordering::Relaxed);
    }
}

fn verify(body: &[u8], sample: &Sample) -> Result<(), String> {
    let digest: String = Sha256::digest(body).iter().map(|b| format!("{b:02x}")).collect();
    if digest == sample.sha256 {
        Ok(())
    } else {
        Err("ダウンロードしたファイルが、実験で使ったものと一致しません。".to_owned())
    }
}

/// 実験のときと同じ形の文書にする。
fn parse(body: &[u8], format: Format) -> Result<Vec<Document>, String> {
    match format {
        Format::JaGovFaqs => {
            #[derive(Deserialize)]
            struct Row {
                #[serde(rename = "Question")]
                question: String,
                #[serde(rename = "Answer")]
                answer: String,
                copyright: String,
            }
            let rows: Vec<Row> = json_lines(body)?;
            Ok(rows
                .into_iter()
                .enumerate()
                .map(|(i, row)| Document {
                    name: Some(format!("faq-{i}")),
                    text: format!("{}\n{}", row.question, row.answer),
                    category: Some(row.copyright),
                })
                .collect())
        }
        Format::ArguAna => {
            #[derive(Deserialize)]
            struct Row {
                #[serde(rename = "_id")]
                id: String,
                text: String,
            }
            let failed = |e: &dyn std::fmt::Display| format!("zipを展開できません: {e}。");
            let mut archive = zip::ZipArchive::new(Cursor::new(body)).map_err(|e| failed(&e))?;
            let mut corpus = Vec::new();
            archive
                .by_name("arguana/corpus.jsonl")
                .map_err(|e| failed(&e))?
                .read_to_end(&mut corpus)
                .map_err(|e| failed(&e))?;
            let rows: Vec<Row> = json_lines(&corpus)?;
            Ok(rows
                .into_iter()
                .map(|row| Document {
                    // 「test-environment-aeghhgwpe-pro02b」の2番目が話題を表す
                    category: row.id.split('-').nth(1).map(str::to_owned),
                    name: Some(row.id),
                    text: row.text,
                })
                .collect())
        }
    }
}

fn json_lines<T: serde::de::DeserializeOwned>(body: &[u8]) -> Result<Vec<T>, String> {
    body.split(|&b| b == b'\n')
        .filter(|line| !line.trim_ascii().is_empty())
        .map(|line| serde_json::from_slice(line).map_err(|e| format!("データを読み取れません: {e}。")))
        .collect()
}

/// 別のスレッドで[`fetch`]を始める。
pub fn start(app: Arc<App>) {
    std::thread::spawn(move || fetch(&app));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn faqは質問と回答をつなげる() {
        let body = "{\"Question\":\"問い\",\"Answer\":\"答え\",\"copyright\":\"国税庁\",\"url\":\"\"}\n\n";
        let documents = parse(body.as_bytes(), Format::JaGovFaqs).unwrap();
        assert_eq!(documents.len(), 1);
        assert_eq!(documents[0].name.as_deref(), Some("faq-0"));
        assert_eq!(documents[0].text, "問い\n答え");
        assert_eq!(documents[0].category.as_deref(), Some("国税庁"));
    }

    #[test]
    fn 議論文はzipの中の本文を使う() {
        use std::io::Write;
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        zip.start_file("arguana/corpus.jsonl", zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(b"{\"_id\":\"test-law-abc-pro01a\",\"title\":\"t\",\"text\":\"body\",\"metadata\":{}}\n").unwrap();
        let body = zip.finish().unwrap().into_inner();
        let documents = parse(&body, Format::ArguAna).unwrap();
        assert_eq!(documents[0].name.as_deref(), Some("test-law-abc-pro01a"));
        assert_eq!(documents[0].text, "body");
        assert_eq!(documents[0].category.as_deref(), Some("law"));
        assert!(parse(b"not a zip", Format::ArguAna).is_err());
    }
}
