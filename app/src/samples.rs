//! 公開されているデータの自動取得(`--samples`)。
//!
//! 「論文から現在までの手法研究の進捗」の6章以降で使った2つ(`faq`と`arguana`)と、長い文書を試すための
//! 2つ(`jnlp`と`crs`)を、配布元からダウンロードし、コレクションとして登録する。
//! 同じ名前のコレクションがあれば、何もしない。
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
use crate::latex;
use crate::server::App;

/// 配布ファイルの形式。
#[derive(Clone, Copy, Debug)]
pub enum Format {
    /// 質問と回答のJSON Lines
    JaGovFaqs,
    /// BEIRで配布されているArguAnaのzip
    ArguAna,
    /// 言語処理学会論文誌LaTeXコーパスのzip
    JnlpLatex,
    /// GovReportのうち、米国議会調査局の報告書のJSON Lines
    CrsReports,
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
    /// ファイルの大きさ。`sha256`がなければ、おおよその値
    pub bytes: u64,
    /// 内容を確かめたファイルのSHA-256。違う内容なら登録しない。
    /// 同じURLのまま更新されるファイルでは`None`
    pub sha256: Option<String>,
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
            sha256: Some("6c0b62f05ebac1c6130612f61d5d7d461ea75a276ecd04bb276b775043b2a4ca".to_owned()),
            format: Format::JaGovFaqs,
        },
        Sample {
            name: "arguana",
            title: "賛否の議論文（英語）",
            page: "https://doi.org/10.5281/zenodo.3973258",
            license: "元のデータはCC BY 4.0、取得するBEIR版の表示はCC BY-SA 4.0",
            url: "https://public.ukp.informatik.tu-darmstadt.de/thakur/BEIR/datasets/arguana.zip".to_owned(),
            bytes: 3_773_617,
            sha256: Some("cfdf79adce27a401b3cd3ea267903134dbfab2c6afeb95d7fe5724a00bf7557b".to_owned()),
            format: Format::ArguAna,
        },
        Sample {
            name: "crs",
            title: "米国議会調査局の報告書（英語・長文）",
            page: "https://huggingface.co/datasets/launch/gov_report",
            license: "CC BY 4.0（元の報告書は米国政府の著作物）",
            url: "https://huggingface.co/datasets/launch/gov_report/resolve/\
                  32feeaede49fed993aef070bc4da09263fd0429a/data/crs_test.jsonl"
                .to_owned(),
            bytes: 19_779_267,
            sha256: Some("bef184f1f4249ee4f145214b9f836a277152d5074395b879bd9ea891c519dece".to_owned()),
            format: Format::CrsReports,
        },
        Sample {
            name: "jnlp",
            title: "論文誌『自然言語処理』の論文（日本語・長文）",
            page: "https://www.anlp.jp/resource/journal_latex/index.html",
            license: "CC BY 4.0（著作権者は言語処理学会）",
            // 3か月ごとに、新しい号を加えたファイルに置き換わる
            url: "https://www.anlp.jp/resource/journal_latex/NLP_LATEX_CORPUS.zip".to_owned(),
            bytes: 19_971_964,
            sha256: None,
            format: Format::JnlpLatex,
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
        println!("公開データを取得しています: {title}(約{}MB)", item.sample.bytes.div_ceil(1_000_000));
        match register(app, item) {
            Ok(documents) => {
                item.set(State::Ready, None);
                println!("公開データを登録しました: {title}({}件)", crate::validation::thousands(documents));
            }
            Err(message) => {
                eprintln!("警告: 公開データ「{title}」を登録できませんでした。{message} 次に起動したときに、もう一度取得します。");
                item.set(State::Failed, Some(message));
            }
        }
    }
}

fn register(app: &App, item: &Item) -> Result<usize, String> {
    let sample = &item.sample;
    item.set(State::Downloading, None);
    // 大きさが変わるファイルは、2倍まで受け取る
    let limit = if sample.sha256.is_some() { sample.bytes } else { sample.bytes * 2 };
    let body = download(&sample.url, limit, &item.received)?;
    verify(&body, sample)?;
    item.set(State::Registering, None);
    let start = Instant::now();
    let documents = parse(&body, sample.format)?;
    if documents.is_empty() {
        return Err("ダウンロードしたファイルに、使える文書がありません。".to_owned());
    }
    let source = dataset::from_documents(documents);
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

/// `limit`を超える分は読まない。途中で切れたファイルは、[`verify`]か[`parse`]で見つかる。
fn download(url: &str, limit: u64, received: &AtomicU64) -> Result<Vec<u8>, String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        .timeout_global(Some(Duration::from_secs(15 * 60)))
        .build()
        .into();
    let failed = |e: &dyn std::fmt::Display| format!("配布元からダウンロードできません: {e}。");
    let response = agent.get(url).call().map_err(|e| failed(&e))?;
    let mut reader = response.into_body().into_reader().take(limit + 1);
    let mut body = Vec::with_capacity(usize::try_from(limit).unwrap_or(0));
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
    let Some(expected) = &sample.sha256 else { return Ok(()) };
    let digest: String = Sha256::digest(body).iter().map(|b| format!("{b:02x}")).collect();
    if digest == *expected {
        Ok(())
    } else {
        Err("ダウンロードしたファイルが、内容を確かめたものと一致しません。".to_owned())
    }
}

/// 配布ファイルを文書にする。`faq`と`arguana`は、実験のときと同じ形にする。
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
        Format::JnlpLatex => papers(body),
        Format::CrsReports => {
            #[derive(Deserialize)]
            struct Row {
                id: String,
                title: String,
                reports: Section,
            }
            let rows: Vec<Row> = json_lines(body)?;
            Ok(rows
                .into_iter()
                .map(|row| {
                    let mut lines = vec![row.title];
                    row.reports.push_to(&mut lines);
                    Document { name: Some(row.id), text: repair_utf8(&lines.join("\n")), category: None }
                })
                .collect())
        }
    }
}

/// 報告書の節。見出し、段落、下の節の順に並ぶ。
#[derive(Deserialize)]
struct Section {
    section_title: String,
    paragraphs: Vec<String>,
    subsections: Vec<Section>,
}

impl Section {
    fn push_to(self, lines: &mut Vec<String>) {
        lines.extend(std::iter::once(self.section_title).chain(self.paragraphs).filter(|line| !line.is_empty()));
        for section in self.subsections {
            section.push_to(lines);
        }
    }
}

/// UTF-8をLatin-1として読んだために文字化けした部分(「—」が3文字になるなど)を、元の文字に戻す。
fn repair_utf8(text: &str) -> String {
    let characters: Vec<char> = text.chars().collect();
    let mut result = String::with_capacity(text.len());
    let mut at = 0;
    while at < characters.len() {
        let length = match characters[at] {
            '\u{c2}'..='\u{df}' => 2,
            '\u{e0}'..='\u{ef}' => 3,
            '\u{f0}'..='\u{f4}' => 4,
            _ => 1,
        };
        let bytes: Option<Vec<u8>> = characters
            .get(at..at + length)
            .and_then(|part| part.iter().map(|&c| u8::try_from(u32::from(c)).ok()).collect());
        match bytes.as_deref().map(std::str::from_utf8) {
            Some(Ok(original)) if length > 1 => {
                result.push_str(original);
                at += length;
            }
            _ => {
                result.push(characters[at]);
                at += 1;
            }
        }
    }
    result
}

/// 使う論文の最後の号(巻、号)。配布ファイルに新しい号が加わっても、同じ論文を使う。
const LAST_ISSUE: (u32, u32) = (33, 4);
/// これより短い記事(巻頭言や学会の案内など)は使わない。文字数。
const MIN_PAPER: usize = 5000;
/// ひらがなの割合がこれより低い論文は、日本語で書かれていないとみなす。
const MIN_HIRAGANA: f64 = 0.1;
/// 1つの論文のソースの上限。
const MAX_SOURCE: u64 = 10_000_000;

/// 論文誌のzipから、日本語の論文の本文を取り出す。
fn papers(body: &[u8]) -> Result<Vec<Document>, String> {
    let failed = |e: &dyn std::fmt::Display| format!("zipを展開できません: {e}。");
    let mut archive = zip::ZipArchive::new(Cursor::new(body)).map_err(|e| failed(&e))?;
    let mut files: Vec<(String, u32, usize)> = (0..archive.len())
        .filter_map(|i| {
            let path = archive.name_for_index(i)?.ok()?;
            let name = path.strip_suffix(".tex")?.rsplit('/').next()?.to_owned();
            // 「V27N04-02」は、27巻4号の2番目の論文
            let (volume, rest) = name.strip_prefix('V')?.split_once('N')?;
            let issue: (u32, u32) = (volume.parse().ok()?, rest.split_once('-')?.0.parse().ok()?);
            (issue <= LAST_ISSUE).then_some((name, issue.0, i))
        })
        .collect();
    files.sort();
    let mut documents = Vec::new();
    for (name, volume, i) in files {
        let mut source = Vec::new();
        archive
            .by_index(i)
            .map_err(|e| failed(&e))?
            .take(MAX_SOURCE)
            .read_to_end(&mut source)
            .map_err(|e| failed(&e))?;
        // UTF-8とShift_JISのファイルが混ざっている。どちらでもなければ使わない
        let Ok((source, _)) = dataset::decode(&source) else { continue };
        let Some(text) = latex::article(&source) else { continue };
        let characters = text.chars().count();
        let hiragana = text.chars().filter(|c| matches!(c, 'ぁ'..='ん')).count();
        if characters >= MIN_PAPER && hiragana as f64 >= characters as f64 * MIN_HIRAGANA {
            // 1巻は1994年
            let category = format!("{}年代", (1993 + volume) / 10 * 10);
            documents.push(Document { name: Some(name), text, category: Some(category) });
        }
    }
    Ok(documents)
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

    #[test]
    fn 報告書は節の順につなげ_文字化けを戻す() {
        let body = "{\"id\":\"R1\",\"title\":\"Title\",\"released_date\":\"\",\"summary\":[],\"reports\":{\"section_title\":\"\",\
                    \"paragraphs\":[],\"subsections\":[{\"section_title\":\"A\",\"paragraphs\":[\"a \\u00e2\\u0080\\u0094 b\",\"Bogot\\u00e1, 22 \\u00c2\\u00a7 2\"],\
                    \"subsections\":[{\"section_title\":\"A1\",\"paragraphs\":[\"c\"],\"subsections\":[]}]}]}}\n";
        let documents = parse(body.as_bytes(), Format::CrsReports).unwrap();
        assert_eq!(documents[0].name.as_deref(), Some("R1"));
        assert_eq!(documents[0].text, "Title\nA\na — b\nBogotá, 22 § 2\nA1\nc");
        assert_eq!(repair_utf8("é"), "é");
        assert_eq!(repair_utf8("naïve â"), "naïve â");
    }

    #[test]
    fn 論文は日本語の長いものだけを号の順に使う() {
        use std::io::Write;
        let paper = |sentence: &str| format!("\\title{{題名}}\n\\section{{序論}}\n{}\n", sentence.repeat(600));
        let japanese = paper("これは日本語の論文である．");
        let (shift_jis, _, _) = encoding_rs::SHIFT_JIS.encode(&japanese);
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, source) in [
            ("C/V27/V27N04-02.tex", japanese.as_bytes()),
            ("C/V06/V06N01-01.tex", &*shift_jis),
            ("C/V28/V28N01-01.tex", paper("This paper is written in English. ").as_bytes()),
            ("C/V29/V29N01-01.tex", "\\section{案内}\n短い記事です．".as_bytes()),
            ("C/V30/V30N01-01.tex", b"\\section{\xff\xff}"),
            ("C/V34/V34N01-01.tex", japanese.as_bytes()),
            ("__MACOSX/C/V27/._V27N04-02.tex", b"x"),
            ("C/Readme.txt", b"x"),
        ] {
            zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(source).unwrap();
        }
        let documents = parse(&zip.finish().unwrap().into_inner(), Format::JnlpLatex).unwrap();
        let names: Vec<_> = documents.iter().map(|d| (d.name.as_deref().unwrap(), d.category.as_deref().unwrap())).collect();
        assert_eq!(names, [("V06N01-01", "1990年代"), ("V27N04-02", "2020年代")]);
        assert!(documents.iter().all(|d| d.text.starts_with("題名\n序論\nこれは日本語の")));
    }
}
