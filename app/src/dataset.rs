//! 検索対象の文書の読み込み。
//!
//! 次のいずれかの形式で置いたデータを読む。文書の番号は、どの形式でもデータ内の順番(1から)になる。
//! - 3ファイル形式: `uid.txt`(名前)、`doc.txt`(本文)、`wakachi.txt`(分かち書き、省略可)の
//!   同じ行が同じ文書を指す
//! - フォルダ形式: `documents`フォルダの`.txt`を1ファイル1文書とし、すぐ下のフォルダ名を分類にする
//! - CSV形式: `documents.csv`の`name`(名前、省略可)、`text`(本文)、`category`(分類、省略可)の列
//!
//! APIで登録するデータ(`crate::collection`)は、JSONかCSVで受け取り、CSV形式で保存する。

use std::path::{Path, PathBuf};
use std::time::Instant;

use crate::search::Index;
use crate::tokenizer::Tokenizer;
use crate::validation::{self, Report, Warning};

/// 1文書の本文の上限(バイト)。誤って大きなファイルを置いたときに、読み込みが終わらなくなるのを防ぐ。
pub const MAX_DOCUMENT_BYTES: usize = 10 * 1024 * 1024;

/// 置き方の説明。データが見つからないときに表示する。
const FORMATS: &str = "  - 3ファイル形式: uid.txt、doc.txt、wakachi.txt(省略可)\n  \
     - フォルダ形式: documentsフォルダに、1文書を1つの.txtファイルにして置く\n  \
     - CSV形式: documents.csv(1行目に name,text,category のような見出しを書く)";

/// フォルダ形式で、警告せずに読み飛ばすファイル(OSやエディターが作るもの)
const IGNORED_FILES: [&str; 2] = ["thumbs.db", "desktop.ini"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Lines,
    Folder,
    Csv,
    /// APIにJSONで送信したデータ。保存するとCSV形式になる
    Json,
}

impl Format {
    pub fn code(self) -> &'static str {
        match self {
            Self::Lines => "lines",
            Self::Folder => "folder",
            Self::Csv => "csv",
            Self::Json => "json",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Lines => "3ファイル形式(uid.txt / doc.txt / wakachi.txt)",
            Self::Folder => "フォルダ形式(documentsフォルダの.txt)",
            Self::Csv => "CSV形式",
            Self::Json => "JSON(APIで送信)",
        }
    }
}

/// 形式ごとに読み込んだ結果。各列の`i`番目が同じ文書を指す。
pub struct Source {
    pub format: Format,
    /// 読み込んだファイルまたはフォルダ
    pub path: PathBuf,
    pub names: Vec<String>,
    pub texts: Vec<String>,
    /// 文書ごとの分類(なければ空文字列)。データが分類を持たない形式なら`None`
    pub categories: Option<Vec<String>>,
    /// エラーや警告で文書の場所を示す文字列(例: `12行目`、`スポーツ/a.txt`)
    pub locations: Vec<String>,
    /// `wakachi.txt`の内容。ない場合は内蔵の解析器で生成する
    pub wakachi: Option<Vec<String>>,
    /// 読み込みの途中で見つかった警告(文字コード、読み飛ばしたファイル)
    pub warnings: Vec<Warning>,
}

pub struct Dataset {
    /// ファイル名またはタイトル
    pub names: Vec<String>,
    /// 原文
    pub texts: Vec<String>,
    /// 文書ごとの分類(なければ空文字列)。データに分類がなければ`None`で、地図では名前から推定する
    pub categories: Option<Vec<String>>,
    pub index: Index,
    /// `wakachi.txt`がなく、本文から分かち書きを生成したかどうか
    pub generated: bool,
    /// 検証の結果
    pub report: Report,
}

impl Dataset {
    /// `path`(フォルダまたは.csvのファイル)からデータを読み、検証する。
    ///
    /// 検索できないデータはエラーにする。検索はできるが確認した方がよい点は、`report`の警告に入れる。
    pub fn load(path: &Path, tokenizer: &Tokenizer) -> Result<Self, String> {
        let start = Instant::now();
        Self::build(read(path)?, start, tokenizer)
    }

    /// 読み込んだデータから索引を作り、検証する。`start`は読み込みを始めた時刻。
    pub fn build(mut source: Source, start: Instant, tokenizer: &Tokenizer) -> Result<Self, String> {
        ensure_usable(&source)?;
        let supplied = source.wakachi.take();
        let generated = supplied.is_none();
        let documents = match supplied {
            Some(documents) => documents,
            None => tokenizer.wakachi_all(&source.texts)?,
        };
        let index = Index::new(documents.iter().map(String::as_str));
        let mut report = validation::inspect(&source, &documents, &index, tokenizer, generated)?;
        report.seconds = start.elapsed().as_secs_f64();

        // 名前のない文書は、画面で区別できるように場所を名前にする
        for (name, location) in source.names.iter_mut().zip(&source.locations) {
            if name.is_empty() {
                name.clone_from(location);
            }
        }
        Ok(Self {
            names: source.names,
            texts: source.texts,
            categories: source.categories,
            index,
            generated,
            report,
        })
    }
}

/// 形式を判定して読み込む。検索できないデータはエラーにする。
pub fn read(path: &Path) -> Result<Source, String> {
    let (format, path) = locate(path)?;
    let source = match format {
        Format::Lines => read_line_files(&path)?,
        Format::Folder => read_folder(&path)?,
        Format::Csv | Format::Json => read_csv(&path)?,
    };
    ensure_usable(&source)?;
    Ok(source)
}

/// 文書が1件もないデータと、大きすぎる文書をエラーにする。
fn ensure_usable(source: &Source) -> Result<(), String> {
    if source.texts.is_empty() {
        return Err(format!("{}に文書が1件もありません。", source.path.display()));
    }
    if let Some(i) = source.texts.iter().position(|t| t.len() > MAX_DOCUMENT_BYTES) {
        return Err(format!(
            "{}の{}は{:.1}MBあり、1文書の上限({}MB)を超えています。",
            source.path.display(),
            source.locations[i],
            source.texts[i].len() as f64 / 1024.0 / 1024.0,
            MAX_DOCUMENT_BYTES / 1024 / 1024
        ));
    }
    Ok(())
}

/// `path`がどの形式のデータかを判定し、読み込むファイルまたはフォルダを返す。
fn locate(path: &Path) -> Result<(Format, PathBuf), String> {
    if path.is_file() {
        return if has_extension(path, "csv") {
            Ok((Format::Csv, path.to_owned()))
        } else {
            Err(format!(
                "{}は読み込めません。ファイルを指定する場合は、.csvのファイルにしてください。\
                 データを置いたフォルダを指定することもできます。",
                path.display()
            ))
        };
    }
    if !path.is_dir() {
        return Err(format!(
            "{}が見つかりません。--dataで、データを置いたフォルダか.csvのファイルを指定してください。",
            path.display()
        ));
    }
    let mut found = Vec::new();
    if path.join("uid.txt").is_file() || path.join("doc.txt").is_file() {
        found.push((Format::Lines, path.to_owned()));
    }
    if path.join("documents").is_dir() {
        found.push((Format::Folder, path.join("documents")));
    }
    if path.join("documents.csv").is_file() {
        found.push((Format::Csv, path.join("documents.csv")));
    }
    match found.len() {
        0 => Err(format!(
            "{}に検索対象のデータがありません。次のいずれかの形式で置いてください。\n{FORMATS}",
            path.display()
        )),
        1 => Ok(found.remove(0)),
        _ => {
            let labels: Vec<&str> = found.iter().map(|(format, _)| format.label()).collect();
            Err(format!(
                "{}に、複数の形式のデータがあります({})。どれを使うか決められないため、\
                 使わない形式のファイルを別の場所へ移してください。\
                 CSV形式は、--dataに.csvのファイルを直接指定することもできます。",
                path.display(),
                labels.join("、")
            ))
        }
    }
}

fn has_extension(path: &Path, extension: &str) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case(extension))
}

/// 3ファイル形式。同じ行番号が同じ文書を指す。
fn read_line_files(directory: &Path) -> Result<Source, String> {
    let mut shift_jis = Vec::new();
    let mut lines = |file: &str| -> Result<Vec<String>, String> {
        let path = directory.join(file);
        let text = read_text(&path, file, &mut shift_jis)?;
        Ok(text.lines().map(str::to_owned).collect())
    };
    let names: Vec<String> = lines("uid.txt")?.iter().map(|l| parse_name(l)).collect();
    let texts = lines("doc.txt")?;
    let wakachi =
        if directory.join("wakachi.txt").exists() { Some(lines("wakachi.txt")?) } else { None };
    let wakachi_lines = wakachi.as_ref().map_or(texts.len(), Vec::len);
    if names.len() != texts.len() || wakachi_lines != texts.len() {
        let wakachi = wakachi.as_ref().map_or("なし".to_owned(), |w| format!("{}行", w.len()));
        return Err(format!(
            "データの行数が一致しません(uid.txt: {}行、doc.txt: {}行、wakachi.txt: {wakachi})。\n\
             同じ行番号が同じ文書を指すように揃えてください。",
            names.len(),
            texts.len()
        ));
    }
    Ok(Source {
        format: Format::Lines,
        path: directory.to_owned(),
        locations: (1..=texts.len()).map(|i| format!("{i}行目")).collect(),
        names,
        texts,
        categories: None,
        wakachi,
        warnings: shift_jis_warning(shift_jis).into_iter().collect(),
    })
}

/// 「カテゴリー番号 名前」の形式から名前を取り出す。番号がなければ全体を名前とみなす。
pub fn parse_name(line: &str) -> String {
    match line.trim().split_once(char::is_whitespace) {
        Some((category, name)) if category.parse::<i64>().is_ok() => name.trim().to_owned(),
        _ => line.trim().to_owned(),
    }
}

/// フォルダ形式。`.txt`を1ファイル1文書とし、`root`のすぐ下のフォルダ名を分類にする。
fn read_folder(root: &Path) -> Result<Source, String> {
    let mut files = Vec::new();
    let mut skipped = Vec::new();
    walk(root, root, &mut files, &mut skipped)?;
    files.sort();

    let mut shift_jis = Vec::new();
    let mut source = Source {
        format: Format::Folder,
        path: root.to_owned(),
        names: Vec::with_capacity(files.len()),
        texts: Vec::with_capacity(files.len()),
        categories: None,
        locations: Vec::with_capacity(files.len()),
        wakachi: None,
        warnings: Vec::new(),
    };
    let mut categories = Vec::with_capacity(files.len());
    for parts in &files {
        let name = parts.join("/");
        let path = parts.iter().fold(root.to_owned(), |path, part| path.join(part));
        let size = std::fs::metadata(&path).map_or(0, |m| m.len());
        if size > MAX_DOCUMENT_BYTES as u64 {
            return Err(format!(
                "{}は{:.1}MBあり、1文書の上限({}MB)を超えています。",
                path.display(),
                size as f64 / 1024.0 / 1024.0,
                MAX_DOCUMENT_BYTES / 1024 / 1024
            ));
        }
        let text = read_text(&path, &name, &mut shift_jis)?;
        source.texts.push(trim_text(&text));
        categories.push(if parts.len() > 1 { parts[0].clone() } else { String::new() });
        source.locations.push(name.clone());
        source.names.push(name);
    }
    if categories.iter().any(|c| !c.is_empty()) {
        source.categories = Some(categories);
    }
    source.warnings.extend(shift_jis_warning(shift_jis));
    if !skipped.is_empty() {
        source.warnings.push(Warning::new(
            "skipped_files",
            format!(
                ".txt以外のファイルが{}件あり、読み飛ばしました。文書にする場合は、拡張子を.txtにしてください。",
                skipped.len()
            ),
            skipped,
        ));
    }
    Ok(source)
}

/// `directory`以下の`.txt`を、`root`からの相対パスの部品の並びとして集める。
fn walk(
    root: &Path,
    directory: &Path,
    files: &mut Vec<Vec<String>>,
    skipped: &mut Vec<String>,
) -> Result<(), String> {
    let entries = std::fs::read_dir(directory)
        .map_err(|e| format!("{}を読み込めません: {e}", directory.display()))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("{}を読み込めません: {e}", directory.display()))?;
        let file_name = entry.file_name().to_string_lossy().into_owned();
        if file_name.starts_with('.') || IGNORED_FILES.contains(&file_name.to_lowercase().as_str())
        {
            continue;
        }
        let path = entry.path();
        let parts: Vec<String> = path
            .strip_prefix(root)
            .unwrap_or(&path)
            .iter()
            .map(|part| part.to_string_lossy().into_owned())
            .collect();
        if path.is_dir() {
            walk(root, &path, files, skipped)?;
        } else if has_extension(&path, "txt") {
            files.push(parts);
        } else {
            skipped.push(parts.join("/"));
        }
    }
    Ok(())
}

/// CSV形式の列の見出しとして受け付ける名前。大文字と小文字は区別しない。
const NAME_COLUMNS: [&str; 4] = ["name", "title", "名前", "タイトル"];
const TEXT_COLUMNS: [&str; 3] = ["text", "content", "本文"];
const CATEGORY_COLUMNS: [&str; 4] = ["category", "分類", "カテゴリ", "カテゴリー"];

/// CSV形式のファイル。
fn read_csv(path: &Path) -> Result<Source, String> {
    let label = path
        .file_name()
        .map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned());
    let mut shift_jis = Vec::new();
    let text = read_text(path, &label, &mut shift_jis)?;
    parse_csv(&text, path, shift_jis)
}

/// CSV形式(RFC 4180)の文字列。1行目は見出しの行で、本文の列が必要。
///
/// `path`は、エラーと警告で示す場所(APIで受け取ったCSVでは「送信したCSV」)。
/// `shift_jis`は、Shift_JISとして読んだファイルの名前。
pub fn parse_csv(text: &str, path: &Path, shift_jis: Vec<String>) -> Result<Source, String> {
    let mut reader = csv::ReaderBuilder::new().flexible(false).from_reader(text.as_bytes());
    let headers = reader.headers().map_err(|e| csv_error(path, e))?.clone();
    let column = |aliases: &[&str]| {
        headers.iter().position(|h| aliases.iter().any(|a| h.trim().eq_ignore_ascii_case(a)))
    };
    let (name_column, category_column) = (column(&NAME_COLUMNS), column(&CATEGORY_COLUMNS));
    let Some(text_column) = column(&TEXT_COLUMNS) else {
        let found: Vec<&str> = headers.iter().collect();
        let hint = if found.len() == 1 && (found[0].contains('\t') || found[0].contains(';')) {
            "区切り文字がカンマ(,)ではないようです。カンマ区切りで保存し直してください。"
        } else {
            "1行目に name,text,category のような見出しを書いてください(name、categoryは省略できます)。"
        };
        return Err(format!(
            "{}の1行目(見出し)に、本文の列(text または 本文)がありません。{hint}\n見つかった見出し: {}",
            path.display(),
            found.join(", ")
        ));
    };

    let mut source = Source {
        format: Format::Csv,
        path: path.to_owned(),
        names: Vec::new(),
        texts: Vec::new(),
        categories: None,
        locations: Vec::new(),
        wakachi: None,
        warnings: Vec::new(),
    };
    let mut categories = Vec::new();
    let mut last_line = 1;
    for record in reader.records() {
        let record = record.map_err(|e| csv_error(path, e))?;
        last_line = record.position().map_or(last_line, |p| p.line());
        let field = |column: Option<usize>| column.and_then(|c| record.get(c)).unwrap_or("");
        source.names.push(field(name_column).trim().to_owned());
        source.texts.push(trim_text(field(Some(text_column))));
        categories.push(field(category_column).trim().to_owned());
        source.locations.push(format!("{last_line}行目"));
    }
    // 引用符が閉じられていないと、ファイルの最後までが1つの値として読まれ、エラーにならない
    if text.bytes().filter(|&b| b == b'"').count() % 2 == 1 {
        return Err(format!(
            "{}のダブルクォート(\")の数が奇数です。{last_line}行目以降で、値を囲む\"が閉じられていないか、\
             \"で囲んでいない値に\"が含まれています。値の中の\"は、\"\"のように2つ重ねてください。",
            path.display()
        ));
    }
    if category_column.is_some() {
        source.categories = Some(categories);
    }
    source.warnings.extend(shift_jis_warning(shift_jis));
    Ok(source)
}

/// APIにJSONで送信された文書。
pub struct Document {
    pub name: Option<String>,
    pub text: String,
    pub category: Option<String>,
}

/// APIにJSONで送信された文書の並び。場所は「3件目」のように順番で示す。
pub fn from_documents(documents: Vec<Document>) -> Source {
    let has_categories = documents.iter().any(|d| d.category.is_some());
    let mut source = Source {
        format: Format::Json,
        path: PathBuf::from("送信したJSON"),
        names: Vec::with_capacity(documents.len()),
        texts: Vec::with_capacity(documents.len()),
        categories: None,
        locations: Vec::with_capacity(documents.len()),
        wakachi: None,
        warnings: Vec::new(),
    };
    let mut categories = Vec::with_capacity(documents.len());
    for (i, document) in documents.into_iter().enumerate() {
        source.names.push(document.name.unwrap_or_default().trim().to_owned());
        source.texts.push(trim_text(&document.text));
        categories.push(document.category.unwrap_or_default().trim().to_owned());
        source.locations.push(format!("{}件目", i + 1));
    }
    if has_categories {
        source.categories = Some(categories);
    }
    source
}

impl Dataset {
    /// CSV形式(UTF-8、BOM付き)で保存する。分類があれば`category`列も書く。
    ///
    /// 書き込み中に止まっても元のファイルが壊れないように、別のファイルに書いてから置き換える。
    pub fn save_csv(&self, path: &Path) -> Result<(), String> {
        let failed = |e: &dyn std::fmt::Display| format!("{}に保存できません: {e}", path.display());
        let mut writer = csv::Writer::from_writer(b"\xEF\xBB\xBF".to_vec());
        let mut row = |fields: &[&str]| writer.write_record(fields).map_err(|e| failed(&e));
        match &self.categories {
            Some(categories) => {
                row(&["name", "text", "category"])?;
                for ((name, text), category) in self.names.iter().zip(&self.texts).zip(categories) {
                    row(&[name, text, category])?;
                }
            }
            None => {
                row(&["name", "text"])?;
                for (name, text) in self.names.iter().zip(&self.texts) {
                    row(&[name, text])?;
                }
            }
        }
        let bytes = writer.into_inner().map_err(|e| failed(&e))?;
        let temporary = path.with_extension("csv.tmp");
        std::fs::write(&temporary, bytes).map_err(|e| failed(&e))?;
        std::fs::rename(&temporary, path).map_err(|e| failed(&e))
    }
}

fn csv_error(path: &Path, error: csv::Error) -> String {
    match error.kind() {
        csv::ErrorKind::UnequalLengths { pos, expected_len, len } => {
            let line = pos.as_ref().map_or(0, csv::Position::line);
            format!(
                "{}の{line}行目は値が{len}個あり、見出しの行の{expected_len}個と合いません。\
                 値にカンマや改行が含まれる場合は、値全体を\"で囲んでください。",
                path.display()
            )
        }
        _ => format!("{}を読み込めません: {error}", path.display()),
    }
}

/// 本文の前後にある改行と、末尾の空白を取り除く。行頭の字下げ(全角空白)は残す。
fn trim_text(text: &str) -> String {
    text.trim_start_matches(['\r', '\n']).trim_end().to_owned()
}

/// ファイルを文字列として読む。
///
/// BOMがあればそれに従う(UTF-8、UTF-16)。BOMがなければUTF-8として読み、読めなければ
/// Shift_JIS(CP932)として読む。UTF-8を先に試すのは、UTF-8の文章がShift_JISとしても
/// 読めてしまい、文字化けすることがあるため。Shift_JISとして読んだファイルは`shift_jis`に加える。
fn read_text(path: &Path, label: &str, shift_jis: &mut Vec<String>) -> Result<String, String> {
    let bytes =
        std::fs::read(path).map_err(|e| format!("{}を読み込めません: {e}", path.display()))?;
    let (text, is_shift_jis) = decode(&bytes).map_err(|line| {
        format!(
            "{}の{line}行目に、文字コードがUTF-8ではない文字があります。\
             Shift_JISとしても読めないため、UTF-8で保存し直してください。",
            path.display()
        )
    })?;
    if is_shift_jis {
        shift_jis.push(label.to_owned());
    }
    Ok(text)
}

/// バイト列を文字列にする。`bool`はShift_JISとして読んだかどうか。
/// 読めなければ、UTF-8として読めなくなった位置の行番号を返す。
pub fn decode(bytes: &[u8]) -> Result<(String, bool), usize> {
    let line_of = |end: usize| bytes[..end].iter().filter(|&&b| b == b'\n').count() + 1;
    if let Some((encoding, bom)) = encoding_rs::Encoding::for_bom(bytes) {
        let body = &bytes[bom..];
        if encoding == encoding_rs::UTF_8 {
            return std::str::from_utf8(body)
                .map(|text| (text.to_owned(), false))
                .map_err(|e| line_of(bom + e.valid_up_to()));
        }
        return encoding
            .decode_without_bom_handling_and_without_replacement(body)
            .map(|text| (text.into_owned(), false))
            .ok_or(1);
    }
    match std::str::from_utf8(bytes) {
        Ok(text) => Ok((text.to_owned(), false)),
        Err(error) => encoding_rs::SHIFT_JIS
            .decode_without_bom_handling_and_without_replacement(bytes)
            .map(|text| (text.into_owned(), true))
            .ok_or_else(|| line_of(error.valid_up_to())),
    }
}

fn shift_jis_warning(files: Vec<String>) -> Option<Warning> {
    (!files.is_empty()).then(|| {
        Warning::new(
            "shift_jis",
            "UTF-8ではないファイルを、Shift_JIS(CP932)として読みました。文字化けしていないか確認してください。\
             UTF-8で保存し直すと、この警告は出なくなります。"
                .to_owned(),
            files,
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 名前に空白があっても取り出せる() {
        assert_eq!(parse_name("1 a.txt"), "a.txt");
        assert_eq!(parse_name("1 my file.txt"), "my file.txt");
        assert_eq!(parse_name("my file.txt"), "my file.txt");
    }

    /// テスト用のフォルダを作る。`files`のパスに「/」があれば、途中のフォルダも作る。
    fn directory(name: &str, files: &[(&str, &[u8])]) -> PathBuf {
        let path = std::env::temp_dir()
            .join(format!("documents-network-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        for (file, bytes) in files {
            let file = path.join(file);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, bytes).unwrap();
        }
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    fn load(name: &str, files: &[(&str, &[u8])]) -> Result<Dataset, String> {
        let path = directory(name, files);
        let result = Dataset::load(&path, &Tokenizer::new().unwrap());
        std::fs::remove_dir_all(&path).unwrap();
        result
    }

    fn read_only(name: &str, files: &[(&str, &[u8])]) -> Result<Source, String> {
        let path = directory(name, files);
        let result = read(&path);
        std::fs::remove_dir_all(&path).unwrap();
        result
    }

    fn codes(data: &Dataset) -> Vec<&str> {
        data.report.warnings.iter().map(|w| w.code).collect()
    }

    #[test]
    fn 分かち書きがなければ生成する() {
        let data = load(
            "generate",
            &[
                ("uid.txt", "\u{feff}1 a\r\n1 b\r\n".as_bytes()),
                ("doc.txt", "犬が走る\r\n猫が鳴く\r\n".as_bytes()),
            ],
        )
        .unwrap();
        assert!(data.generated);
        assert_eq!(data.names, ["a", "b"]);
        assert_eq!(data.texts, ["犬が走る", "猫が鳴く"]);
        assert!(data.categories.is_none());
        assert_eq!(data.index.search("猫", 10).hits.len(), 2);
        assert_eq!(data.report.format, "lines");
    }

    #[test]
    fn 行数が違えばエラーにする() {
        let error = load(
            "mismatch",
            &[
                ("uid.txt", b"1 a\n"),
                ("doc.txt", "犬\n猫\n".as_bytes()),
                ("wakachi.txt", "犬\n猫\n".as_bytes()),
            ],
        )
        .err()
        .unwrap();
        assert!(error.contains("uid.txt: 1行、doc.txt: 2行、wakachi.txt: 2行"), "{error}");
    }

    #[test]
    fn フォルダ形式はサブフォルダ名を分類にし本文の改行を残す() {
        let data = load(
            "folder",
            &[
                ("documents/スポーツ/b.txt", "野球の試合\r\n\r\n延長戦になった\r\n".as_bytes()),
                ("documents/スポーツ/a.txt", "サッカーの試合".as_bytes()),
                ("documents/料理/c.TXT", "\u{feff}カレーの作り方".as_bytes()),
                ("documents/メモ.txt", "分類のない文書".as_bytes()),
                ("documents/画像.png", b"\x89PNG"),
                ("documents/.hidden.txt", b"x"),
                ("documents/Thumbs.db", b"x"),
            ],
        )
        .unwrap();
        assert_eq!(data.names, ["スポーツ/a.txt", "スポーツ/b.txt", "メモ.txt", "料理/c.TXT"]);
        assert_eq!(data.texts[1], "野球の試合\r\n\r\n延長戦になった");
        assert_eq!(data.texts[3], "カレーの作り方");
        assert_eq!(data.categories.as_deref().unwrap(), ["スポーツ", "スポーツ", "", "料理"]);
        assert_eq!(data.report.format, "folder");
        let skipped = data.report.warnings.iter().find(|w| w.code == "skipped_files").unwrap();
        assert_eq!(skipped.examples, ["画像.png"]);
        assert!(codes(&data).contains(&"missing_category"));
    }

    #[test]
    fn サブフォルダがなければ分類を持たない() {
        let data = load(
            "flat",
            &[("documents/a.txt", "犬".as_bytes()), ("documents/b.txt", "猫".as_bytes())],
        )
        .unwrap();
        assert!(data.categories.is_none());
        assert_eq!(data.names, ["a.txt", "b.txt"]);
    }

    #[test]
    fn csvは引用符で囲んだ改行とカンマを読み見出しは日本語でもよい() {
        let csv = "\u{feff}名前,本文,分類\r\n\
                   a,\"犬が走る、\r\nそして\"\"止まる\"\"\",動物\r\n\
                   \r\n\
                   b,\"猫,鳴く\",\r\n";
        let data = load("csv", &[("documents.csv", csv.as_bytes())]).unwrap();
        assert_eq!(data.names, ["a", "b"]);
        assert_eq!(data.texts, ["犬が走る、\r\nそして\"止まる\"", "猫,鳴く"]);
        assert_eq!(data.categories.as_deref().unwrap(), ["動物", ""]);
        assert_eq!(data.report.format, "csv");
    }

    #[test]
    fn csvは名前の列を省略でき場所を名前にする() {
        let data =
            load("csv-text-only", &[("documents.csv", "text\n犬が走る\n猫が鳴く\n".as_bytes())])
                .unwrap();
        assert_eq!(data.names, ["2行目", "3行目"]);
        assert!(data.categories.is_none());
        assert!(codes(&data).contains(&"empty_name"));
    }

    #[test]
    fn csvのファイルを直接指定できる() {
        let path = directory("csv-file", &[("my.csv", "name,text\na,犬\n".as_bytes())]);
        let data = Dataset::load(&path.join("my.csv"), &Tokenizer::new().unwrap());
        let other = Dataset::load(&path, &Tokenizer::new().unwrap()).err().unwrap();
        std::fs::remove_dir_all(&path).unwrap();
        assert_eq!(data.unwrap().names, ["a"]);
        assert!(other.contains("検索対象のデータがありません"), "{other}");
    }

    #[test]
    fn shift_jisのcsvは警告して読む() {
        let (bytes, _, _) = encoding_rs::SHIFT_JIS.encode("name,text\nあ,日本語の文章\n");
        let data = load("sjis", &[("documents.csv", &bytes)]).unwrap();
        assert_eq!(data.texts, ["日本語の文章"]);
        assert!(codes(&data).contains(&"shift_jis"));
    }

    #[test]
    fn 文字コードが読めなければ行番号を示す() {
        let error =
            read_only("broken", &[("documents.csv", b"name,text\na,ok\nb,\xff\xff\n")]).err().unwrap();
        assert!(error.contains("3行目に、文字コードがUTF-8ではない"), "{error}");
    }

    #[test]
    fn utf16のbomがあれば読める() {
        let mut bytes = vec![0xff, 0xfe];
        bytes.extend("text\n犬\n".encode_utf16().flat_map(u16::to_le_bytes));
        let source = read_only("utf16", &[("documents.csv", &bytes)]).unwrap();
        assert_eq!(source.texts, ["犬"]);
    }

    #[test]
    fn csvの列の数が違えば行番号を示す() {
        let error =
            read_only("columns", &[("documents.csv", b"name,text\na,b\nc,d,e\n")]).err().unwrap();
        assert!(error.contains("3行目は値が3個あり、見出しの行の2個と合いません"), "{error}");
    }

    #[test]
    fn csvの引用符の閉じ忘れはエラーにする() {
        let error =
            read_only("quote", &[("documents.csv", b"name,text\na,\"b\nc,d\n")]).err().unwrap();
        assert!(error.contains("ダブルクォート(\")の数が奇数です。2行目以降"), "{error}");
    }

    #[test]
    fn csvに本文の列がなければ見出しを示す() {
        let error = read_only("header", &[("documents.csv", b"title,body\na,b\n")]).err().unwrap();
        assert!(error.contains("見つかった見出し: title, body"), "{error}");
        let error = read_only("tab", &[("documents.csv", b"name\ttext\na\tb\n")]).err().unwrap();
        assert!(error.contains("区切り文字がカンマ(,)ではない"), "{error}");
    }

    #[test]
    fn 複数の形式があればエラーにする() {
        let error = read_only(
            "multiple",
            &[("doc.txt", "犬".as_bytes()), ("uid.txt", b"a"), ("documents.csv", b"text\nx\n")],
        )
        .err()
        .unwrap();
        assert!(error.contains("複数の形式のデータがあります"), "{error}");
    }

    #[test]
    fn 文書がなければエラーにする() {
        let error = read_only("empty", &[("documents.csv", b"name,text\n")]).err().unwrap();
        assert!(error.contains("文書が1件もありません"), "{error}");
        let error = read_only("nothing", &[("readme.md", b"x")]).err().unwrap();
        assert!(error.contains("フォルダ形式"), "{error}");
    }
}
