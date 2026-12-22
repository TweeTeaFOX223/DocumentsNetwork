//! 検索対象のデータの集まり(コレクション)。
//!
//! 起動時に`--data`から読み込んだデータを`default`とし、APIでは変更できないようにする。
//! APIで登録したデータは、保存先のフォルダ(既定は`0_collections`)に
//! `<名前>/documents.csv`(文書)と`<名前>/report.json`(検証の結果)として保存する。
//!
//! 登録したコレクションは、使われたときに読み込む。メモリに置くのは最大`max_loaded`個で、
//! 超えたら最も長く使われていないものを外す。`default`は常にメモリに置く。
//! 外したコレクションを検索中の要求は、そのまま最後まで続く(`Arc`で持っているため)。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::dataset::Dataset;
use crate::overview::MapCache;
use crate::split::Splitter;
use crate::tokenizer::Tokenizer;

/// `--data`から読み込んだコレクションの名前
pub const DEFAULT: &str = "default";
/// 保存先のフォルダで、1つのコレクションの文書を書くファイル
pub const FILE: &str = "documents.csv";
/// 検証の結果を書くファイル。起動時はこれだけを読み、文書は使われたときに読み込む
pub const REPORT: &str = "report.json";
/// `report.json`のうち、検証の結果ではなく、元にした`documents.csv`の状態([`Stamp`])を書く項目
const STAMP: &str = "csv";
/// 同時にメモリに置く、登録したコレクションの数の既定値(`default`は数えない)
pub const DEFAULT_MAX_LOADED: usize = 2;
/// 名前の長さの上限
const MAX_NAME: usize = 64;
/// Windowsでフォルダ名に使えない名前
const RESERVED: [&str; 22] = [
    "con", "prn", "aux", "nul", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8",
    "com9", "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9",
];

pub struct Collection {
    pub name: String,
    pub dataset: Dataset,
    /// コーパス全体の地図(おまけの機能)の計算結果
    pub map: MapCache,
    /// `--data`から読み込んだもの。APIでは変更できない
    pub read_only: bool,
    /// 全文書の意味のベクトル。`HYBRID`の検索で最初に使うときに計算する
    pub semantic: OnceLock<Vec<f32>>,
    /// 話題ごとに分けて検索するための準備。最初に使うときに計算する
    pub splitter: OnceLock<Splitter>,
}

impl Collection {
    fn new(name: &str, dataset: Dataset, read_only: bool) -> Arc<Self> {
        Arc::new(Self {
            name: name.to_owned(),
            dataset,
            map: MapCache::default(),
            read_only,
            semantic: OnceLock::new(),
            splitter: OnceLock::new(),
        })
    }
}

/// メモリに読み込まなくても分かる、コレクションの概要。
#[derive(Clone, Debug)]
pub struct Summary {
    pub name: String,
    pub read_only: bool,
    /// 今メモリにあるかどうか
    pub loaded: bool,
    pub documents: usize,
    /// 単語の種類
    pub vocabulary: usize,
    /// 検証の警告の種類の数
    pub warnings: usize,
    /// 登録したとき(または概要を作り直したとき)の検証の結果。`validation::Report`をJSONにしたもの
    pub report: Arc<Value>,
}

/// 登録の結果。
#[derive(Debug, PartialEq, Eq)]
pub enum Saved {
    Created,
    Replaced,
}

/// 変更できない理由。
#[derive(Debug, PartialEq, Eq)]
pub enum Refused {
    /// 名前が規則に合わない
    InvalidName(String),
    /// `default`は変更できない
    ReadOnly,
    /// 保存先がない
    NoStore,
    NotFound,
    /// 保存できない(ディスクの誤りなど)
    Failed(String),
}

/// `documents.csv`の大きさと更新日時。概要を作ったときから変わっていないかを調べる。
///
/// `report.json`との新旧では比べない。更新日時の古いファイルで差し替えられると、気付けないため。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Stamp {
    bytes: u64,
    /// 1970年からのナノ秒
    modified: u64,
}

impl Stamp {
    fn of(directory: &Path) -> Option<Self> {
        let metadata = std::fs::metadata(directory.join(FILE)).ok()?;
        let modified = metadata.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?;
        Some(Self { bytes: metadata.len(), modified: u64::try_from(modified.as_nanos()).ok()? })
    }
}

/// 保存先にある、登録したコレクション1つ。
struct Entry {
    summary: Summary,
    /// `summary`の元にした`documents.csv`の状態
    stamp: Option<Stamp>,
    loaded: Option<Arc<Collection>>,
    /// 最後に使った順番。大きいほど新しい
    last_used: u64,
    /// 読み込み・登録・削除を、コレクションごとに1つずつ行うための鍵。
    /// 同時に同じコレクションを求められても、読み込みは1回で済む
    gate: Arc<Mutex<()>>,
}

pub struct Collections {
    default: Arc<Collection>,
    default_summary: Summary,
    entries: Mutex<BTreeMap<String, Entry>>,
    /// APIで登録したデータの保存先。`None`ならAPIでは登録できない
    store: Option<PathBuf>,
    /// 登録と削除を1つずつ行い、保存先のファイルを同時に書き換えないようにする
    writing: Mutex<()>,
    /// 保存先からの読み込みを1つずつ行い、同時に多くのコレクションを求められてもメモリを使いすぎない
    /// ようにする。`gate`の後に取る
    loading: Mutex<()>,
    max_loaded: usize,
    clock: AtomicU64,
}

/// 鍵を持っていたスレッドが異常終了しても、続けて使う(守っているデータは常に整合している)。
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

fn summarize(name: &str, read_only: bool, report: Value) -> Summary {
    let number = |key: &str| report.get(key).and_then(Value::as_u64).unwrap_or(0) as usize;
    Summary {
        name: name.to_owned(),
        read_only,
        loaded: false,
        documents: number("documents"),
        vocabulary: number("vocabulary"),
        warnings: report.get("warnings").and_then(Value::as_array).map_or(0, Vec::len),
        report: Arc::new(report),
    }
}

fn report_of(dataset: &Dataset) -> Value {
    serde_json::to_value(&dataset.report).unwrap_or(Value::Null)
}

/// `report.json`を読む。`documents.csv`が作ったときから変わっている(手で書き換えた)場合や、
/// 読めない場合は`None`。
fn read_report(directory: &Path, stamp: Option<Stamp>) -> Option<Value> {
    let mut report: Value = serde_json::from_slice(&std::fs::read(directory.join(REPORT)).ok()?).ok()?;
    let recorded: Stamp = serde_json::from_value(report.as_object_mut()?.remove(STAMP)?).ok()?;
    report.get("documents")?.as_u64()?;
    // 前の版で保存した概要にはない項目。作り直して加える
    report.get("latinText")?.as_bool()?;
    (Some(recorded) == stamp).then_some(report)
}

/// 概要を保存する。`documents.csv`から作り直せるため、書けなくても続ける。古い概要は残さない。
fn save_report(directory: &Path, report: &Value, stamp: Option<Stamp>) {
    if let Err(message) = write_report(directory, report, stamp) {
        let _ = std::fs::remove_file(directory.join(REPORT));
        eprintln!("警告: {message}(次に起動したときに作り直します)");
    }
}

fn write_report(directory: &Path, report: &Value, stamp: Option<Stamp>) -> Result<(), String> {
    let failed = |e: &dyn std::fmt::Display| format!("{}に保存できません: {e}", directory.join(REPORT).display());
    let mut report = report.clone();
    if let Some(fields) = report.as_object_mut() {
        fields.insert(STAMP.to_owned(), serde_json::to_value(stamp).map_err(|e| failed(&e))?);
    }
    let bytes = serde_json::to_vec_pretty(&report).map_err(|e| failed(&e))?;
    let temporary = directory.join(format!("{REPORT}.tmp"));
    std::fs::write(&temporary, bytes).map_err(|e| failed(&e))?;
    std::fs::rename(&temporary, directory.join(REPORT)).map_err(|e| failed(&e))
}

impl Collections {
    pub fn new(default: Dataset) -> Self {
        let default_summary = Summary {
            loaded: true,
            ..summarize(DEFAULT, true, report_of(&default))
        };
        Self {
            default: Collection::new(DEFAULT, default, true),
            default_summary,
            entries: Mutex::new(BTreeMap::new()),
            store: None,
            writing: Mutex::new(()),
            loading: Mutex::new(()),
            max_loaded: DEFAULT_MAX_LOADED,
            clock: AtomicU64::new(0),
        }
    }

    /// 同時にメモリに置く、登録したコレクションの数(1以上)。
    pub fn set_max_loaded(&mut self, max_loaded: usize) {
        self.max_loaded = max_loaded.max(1);
    }

    pub fn max_loaded(&self) -> usize {
        self.max_loaded
    }

    /// 保存先を決め、保存してあるコレクションの概要を読む。文書は使われたときに読み込む。
    ///
    /// `report.json`がない(手で置いた)か、`documents.csv`がその後に
    /// 変わっている場合は、一度読み込んで作り直す。
    /// 読み込めなかったコレクションは飛ばし、その理由を返す。保存先がまだなければ何もしない
    /// (最初に登録したときに作る)。
    pub fn open_store(&mut self, store: PathBuf, tokenizer: &Tokenizer) -> Vec<String> {
        let mut problems = Vec::new();
        let mut directories: Vec<(String, PathBuf)> = std::fs::read_dir(&store)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|entry| entry.path().is_dir())
            .map(|entry| (entry.file_name().to_string_lossy().into_owned(), entry.path()))
            .collect();
        directories.sort();
        let entries = self.entries.get_mut().unwrap_or_else(|e| e.into_inner());
        for (name, directory) in directories {
            if check_name(&name).is_err() || !directory.join(FILE).is_file() {
                continue;
            }
            let stamp = Stamp::of(&directory);
            let report = match read_report(&directory, stamp) {
                Some(report) => report,
                None => match Dataset::load(&directory.join(FILE), tokenizer) {
                    Ok(dataset) => {
                        let report = report_of(&dataset);
                        if let Err(message) = write_report(&directory, &report, stamp) {
                            problems.push(message);
                        }
                        report
                    }
                    Err(message) => {
                        problems.push(format!("{name}を読み込めません: {message}"));
                        continue;
                    }
                },
            };
            let summary = summarize(&name, false, report);
            entries.insert(name, Entry { summary, stamp, loaded: None, last_used: 0, gate: Arc::default() });
        }
        self.store = Some(store);
        problems
    }

    pub fn store(&self) -> Option<&Path> {
        self.store.as_deref()
    }

    /// 起動時に`--data`から読み込んだコレクション。
    pub fn default(&self) -> &Arc<Collection> {
        &self.default
    }

    fn tick(&self) -> u64 {
        self.clock.fetch_add(1, Ordering::Relaxed) + 1
    }

    /// 概要。文書は読み込まない。
    pub fn summary(&self, name: &str) -> Option<Summary> {
        if name == DEFAULT {
            return Some(self.default_summary.clone());
        }
        lock(&self.entries).get(name).map(|entry| Summary { loaded: entry.loaded.is_some(), ..entry.summary.clone() })
    }

    /// 名前の順。`default`も含む。文書は読み込まない。
    pub fn list(&self) -> Vec<Summary> {
        let entries = lock(&self.entries);
        let mut list: Vec<Summary> = entries
            .values()
            .map(|entry| Summary { loaded: entry.loaded.is_some(), ..entry.summary.clone() })
            .collect();
        list.push(self.default_summary.clone());
        list.sort_by(|a, b| a.name.cmp(&b.name));
        list
    }

    /// メモリにあれば返す。読み込みはしない(`None`なら、ないかメモリにない)。
    pub fn loaded(&self, name: &str) -> Option<Arc<Collection>> {
        if name == DEFAULT {
            return Some(self.default.clone());
        }
        let mut entries = lock(&self.entries);
        let entry = entries.get_mut(name)?;
        let collection = entry.loaded.clone()?;
        entry.last_used = self.tick();
        Some(collection)
    }

    /// メモリになければ保存先から読み込んで返す。読み込みには、文書数によって数秒かかる。
    ///
    /// `Ok(None)`はコレクションがないこと、`Err`は保存したファイルを読み込めないことを表す。
    pub fn get(&self, name: &str, tokenizer: &Tokenizer) -> Result<Option<Arc<Collection>>, String> {
        loop {
            let gate = {
                if let Some(collection) = self.loaded(name) {
                    return Ok(Some(collection));
                }
                match lock(&self.entries).get(name) {
                    Some(entry) => entry.gate.clone(),
                    None => return Ok(None),
                }
            };
            let _loading = lock(&gate);
            // 鍵を待つ間に、ほかの要求が読み込んだか、削除して登録し直したかもしれない
            let known = match lock(&self.entries).get(name) {
                None => return Ok(None),
                Some(entry) if !Arc::ptr_eq(&entry.gate, &gate) => continue,
                Some(entry) if entry.loaded.is_some() => continue,
                Some(entry) => entry.stamp,
            };
            let _one_at_a_time = lock(&self.loading);
            let store = self.store.as_ref().ok_or_else(|| "保存先がありません。".to_owned())?;
            let directory = store.join(name);
            let stamp = Stamp::of(&directory);
            let dataset = Dataset::load(&directory.join(FILE), tokenizer)
                .map_err(|message| format!("コレクション{name}を読み込めません: {message}"))?;
            // 起動した後にファイルが書き換えられていたら、概要も合わせる
            let update = (stamp.is_none() || stamp != known).then(|| {
                let report = report_of(&dataset);
                save_report(&directory, &report, stamp);
                (summarize(name, false, report), stamp)
            });
            let collection = Collection::new(name, dataset, false);
            // 鍵を持っている間は、登録も削除もされない
            self.install(name, update, collection.clone());
            return Ok(Some(collection));
        }
    }

    /// メモリに置き、上限を超えたら最も長く使われていないものを外す。`update`は新しい概要。
    fn install(&self, name: &str, update: Option<(Summary, Option<Stamp>)>, collection: Arc<Collection>) {
        let mut entries = lock(&self.entries);
        let last_used = self.tick();
        match entries.get_mut(name) {
            Some(entry) => {
                if let Some((summary, stamp)) = update {
                    entry.summary = summary;
                    entry.stamp = stamp;
                }
                entry.loaded = Some(collection);
                entry.last_used = last_used;
            }
            None => {
                let (summary, stamp) = update.expect("新しいコレクションには概要がある");
                let entry = Entry { summary, stamp, loaded: Some(collection), last_used, gate: Arc::default() };
                entries.insert(name.to_owned(), entry);
            }
        }
        loop {
            let loaded: Vec<(&String, u64)> = entries
                .iter()
                .filter(|(_, entry)| entry.loaded.is_some())
                .map(|(key, entry)| (key, entry.last_used))
                .collect();
            if loaded.len() <= self.max_loaded {
                break;
            }
            let oldest = loaded
                .into_iter()
                .filter(|(key, _)| key.as_str() != name)
                .min_by_key(|&(_, used)| used)
                .map(|(key, _)| key.clone());
            match oldest {
                Some(key) => entries.get_mut(&key).expect("一覧にある").loaded = None,
                None => break,
            }
        }
    }

    /// 保存先に書き込んでから、検索に使うデータを差し替える。差し替えたデータはメモリに置く。
    ///
    /// 検索中の要求は古いデータで続き、次の要求から新しいデータを使う。
    ///
    /// `documents.csv`を置き換えられたら成功、置き換えられなければ何も変えずに失敗とする。
    /// `report.json`は`documents.csv`から作り直せるため、書けなくても失敗にしない。
    pub fn save(&self, name: &str, dataset: Dataset) -> Result<Saved, Refused> {
        let directory = self.writable(name)?;
        let _writing = lock(&self.writing);
        let gate = lock(&self.entries).get(name).map(|entry| entry.gate.clone());
        let _loading = gate.as_ref().map(|gate| lock(gate));
        let existed = directory.exists();
        std::fs::create_dir_all(&directory).map_err(|e| {
            Refused::Failed(format!("{}を作れません: {e}", directory.display()))
        })?;
        if let Err(message) = dataset.save_csv(&directory.join(FILE)) {
            if !existed {
                let _ = std::fs::remove_dir(&directory);
            }
            return Err(Refused::Failed(message));
        }
        let report = report_of(&dataset);
        let stamp = Stamp::of(&directory);
        save_report(&directory, &report, stamp);
        let collection = Collection::new(name, dataset, false);
        self.install(name, Some((summarize(name, false, report), stamp)), collection);
        Ok(if gate.is_some() { Saved::Replaced } else { Saved::Created })
    }

    /// 保存先から削除し、検索に使えないようにする。
    pub fn delete(&self, name: &str) -> Result<(), Refused> {
        let directory = self.writable(name)?;
        let _writing = lock(&self.writing);
        let gate = lock(&self.entries).get(name).map(|entry| entry.gate.clone()).ok_or(Refused::NotFound)?;
        let _loading = lock(&gate);
        if directory.exists() {
            std::fs::remove_dir_all(&directory).map_err(|e| {
                Refused::Failed(format!("{}を削除できません: {e}", directory.display()))
            })?;
        }
        lock(&self.entries).remove(name);
        Ok(())
    }

    /// 変更できる名前なら、保存先のフォルダを返す。
    fn writable(&self, name: &str) -> Result<PathBuf, Refused> {
        if name == DEFAULT {
            return Err(Refused::ReadOnly);
        }
        check_name(name).map_err(Refused::InvalidName)?;
        let store = self.store.as_ref().ok_or(Refused::NoStore)?;
        Ok(store.join(name))
    }
}

/// コレクションの名前の規則。フォルダ名に使うため、どのOSでも安全な文字に限る。
///
/// 英小文字、数字、`-`、`_`の64文字以内で、英小文字か数字で始める。大文字を使えないのは、
/// Windowsではフォルダ名の大文字と小文字を区別しないため。
pub fn check_name(name: &str) -> Result<(), String> {
    let valid = !name.is_empty()
        && name.len() <= MAX_NAME
        && name.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
        && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_');
    if !valid {
        return Err(format!(
            "名前は、英小文字・数字・「-」・「_」の{MAX_NAME}文字以内で、英小文字か数字で始めてください: {name}"
        ));
    }
    if RESERVED.contains(&name) {
        return Err(format!("{name}はWindowsで使えない名前のため、別の名前にしてください。"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dataset::{from_documents, Document};
    use std::time::Instant;

    #[test]
    fn 名前の規則() {
        for name in ["news", "news-2026_01", "1st"] {
            assert!(check_name(name).is_ok(), "{name}");
        }
        for name in ["", "News", "-a", "a/b", "..", "a b", "日本語", "con", &"a".repeat(65)] {
            assert!(check_name(name).is_err(), "{name}");
        }
    }

    fn dataset(texts: &[&str], tokenizer: &Tokenizer) -> Dataset {
        let documents = texts
            .iter()
            .enumerate()
            .map(|(i, t)| Document {
                name: Some(format!("d{i}")),
                text: t.to_string(),
                category: (i == 0).then(|| "分類".to_owned()),
            })
            .collect();
        Dataset::build(from_documents(documents), Instant::now(), tokenizer).unwrap()
    }

    fn temporary_store(label: &str) -> PathBuf {
        let store = std::env::temp_dir()
            .join(format!("documents-network-store-{label}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&store);
        store
    }

    fn loaded(collections: &Collections) -> Vec<String> {
        collections.list().into_iter().filter(|s| s.loaded && !s.read_only).map(|s| s.name).collect()
    }

    #[test]
    fn 保存したデータを次の起動で読み込む() {
        let tokenizer = Tokenizer::new().unwrap();
        let store = temporary_store("reopen");

        let mut collections = Collections::new(dataset(&["既定の文書"], &tokenizer));
        assert_eq!(collections.save("news", dataset(&["犬"], &tokenizer)), Err(Refused::NoStore));
        assert!(collections.open_store(store.clone(), &tokenizer).is_empty());
        let texts = ["犬が走る、\r\n\"速い\"", "猫が鳴く"];
        assert_eq!(collections.save("news", dataset(&texts, &tokenizer)), Ok(Saved::Created));
        assert_eq!(collections.save("news", dataset(&texts, &tokenizer)), Ok(Saved::Replaced));
        assert_eq!(collections.save("default", dataset(&texts, &tokenizer)), Err(Refused::ReadOnly));
        assert!(matches!(collections.save("News", dataset(&texts, &tokenizer)), Err(Refused::InvalidName(_))));
        assert!(store.join("news").join(REPORT).is_file());

        // 次の起動では概要だけを読み、文書は使われたときに読み込む
        let mut reopened = Collections::new(dataset(&["既定の文書"], &tokenizer));
        assert!(reopened.open_store(store.clone(), &tokenizer).is_empty());
        let summary = reopened.summary("news").unwrap();
        assert_eq!((summary.documents, summary.loaded, summary.read_only), (2, false, false));
        assert!(reopened.loaded("news").is_none());
        let news = reopened.get("news", &tokenizer).unwrap().unwrap();
        assert_eq!(news.dataset.texts, texts);
        assert_eq!(news.dataset.names, ["d0", "d1"]);
        assert_eq!(news.dataset.categories.as_deref().unwrap(), ["分類", ""]);
        assert!(!news.read_only);
        assert!(reopened.summary("news").unwrap().loaded);
        let names: Vec<String> = reopened.list().into_iter().map(|c| c.name).collect();
        assert_eq!(names, ["default", "news"]);
        assert!(reopened.get("nothing", &tokenizer).unwrap().is_none());

        assert_eq!(reopened.delete("news"), Ok(()));
        assert_eq!(reopened.delete("news"), Err(Refused::NotFound));
        assert_eq!(reopened.delete("default"), Err(Refused::ReadOnly));
        assert!(!store.join("news").exists());
        assert!(reopened.get("news", &tokenizer).unwrap().is_none());
        std::fs::remove_dir_all(&store).unwrap();
    }

    #[test]
    fn 保存に失敗したら何も変えず概要だけ書けなければ登録する() {
        let tokenizer = Tokenizer::new().unwrap();
        let store = temporary_store("failure");
        let mut collections = Collections::new(dataset(&["既定の文書"], &tokenizer));
        collections.set_max_loaded(1);
        collections.open_store(store.clone(), &tokenizer);
        collections.save("news", dataset(&["古い"], &tokenizer)).unwrap();
        let texts = |collections: &Collections, name: &str| {
            collections.get(name, &tokenizer).unwrap().unwrap().dataset.texts.clone()
        };

        // 書き込み先と同じ名前のフォルダがあると、ファイルを書けない
        let blocked = store.join("news").join("documents.csv.tmp");
        std::fs::create_dir(&blocked).unwrap();
        let result = collections.save("news", dataset(&["新しい", "データ"], &tokenizer));
        assert!(matches!(result, Err(Refused::Failed(_))), "{result:?}");
        std::fs::remove_dir(&blocked).unwrap();
        assert_eq!(texts(&collections, "news"), ["古い"]);
        collections.save("other", dataset(&["別"], &tokenizer)).unwrap();
        assert_eq!(loaded(&collections), ["other"]);
        assert_eq!(texts(&collections, "news"), ["古い"], "読み込み直しても古いデータのまま");

        // 概要だけ書けないときは、登録は成功し、メモリ、保存先、次の起動のどれでも新しいデータになる
        for (name, saved) in [("news", Saved::Replaced), ("first", Saved::Created)] {
            std::fs::create_dir_all(store.join(name).join("report.json.tmp")).unwrap();
            assert_eq!(collections.save(name, dataset(&["新しい", "データ"], &tokenizer)), Ok(saved));
            assert_eq!(collections.summary(name).unwrap().documents, 2);
            collections.get("other", &tokenizer).unwrap().unwrap();
            assert_eq!(texts(&collections, name), ["新しい", "データ"]);
            assert!(!store.join(name).join(REPORT).exists());
            std::fs::remove_dir(store.join(name).join("report.json.tmp")).unwrap();
        }
        let mut reopened = Collections::new(dataset(&["既定の文書"], &tokenizer));
        assert!(reopened.open_store(store.clone(), &tokenizer).is_empty());
        assert_eq!(reopened.summary("news").unwrap().documents, 2);
        assert_eq!(reopened.summary("first").unwrap().documents, 2);
        std::fs::remove_dir_all(&store).unwrap();
    }

    #[test]
    fn 上限を超えたら最も長く使われていないものを外す() {
        let tokenizer = Tokenizer::new().unwrap();
        let store = temporary_store("limit");
        let mut collections = Collections::new(dataset(&["既定の文書"], &tokenizer));
        collections.set_max_loaded(2);
        collections.open_store(store.clone(), &tokenizer);
        for name in ["a", "b", "c"] {
            collections.save(name, dataset(&[name, "共通"], &tokenizer)).unwrap();
        }
        // 登録した順に使ったことになり、最も古いaを外す
        assert_eq!(loaded(&collections), ["b", "c"]);

        // 外す前に取り出したものは、外した後も使える
        let b = collections.loaded("b").unwrap();
        let a = collections.get("a", &tokenizer).unwrap().unwrap();
        assert_eq!(loaded(&collections), ["a", "b"]);
        assert_eq!(a.dataset.texts, ["a", "共通"]);
        collections.get("c", &tokenizer).unwrap().unwrap();
        assert_eq!(loaded(&collections), ["a", "c"]);
        assert_eq!(b.dataset.texts, ["b", "共通"]);
        assert!(collections.default().dataset.texts.len() == 1);

        // 上限は1以上
        collections.set_max_loaded(0);
        collections.get("b", &tokenizer).unwrap().unwrap();
        assert_eq!(loaded(&collections), ["b"]);
        std::fs::remove_dir_all(&store).unwrap();
    }

    #[test]
    fn 同時に求められても読み込みは1回() {
        let tokenizer = Tokenizer::new().unwrap();
        let store = temporary_store("concurrent");
        let mut first = Collections::new(dataset(&["既定の文書"], &tokenizer));
        first.open_store(store.clone(), &tokenizer);
        first.save("news", dataset(&["犬", "猫"], &tokenizer)).unwrap();

        let mut collections = Collections::new(dataset(&["既定の文書"], &tokenizer));
        collections.open_store(store.clone(), &tokenizer);
        let found: Vec<Arc<Collection>> = std::thread::scope(|scope| {
            let handles: Vec<_> = (0..4)
                .map(|_| scope.spawn(|| collections.get("news", &tokenizer).unwrap().unwrap()))
                .collect();
            handles.into_iter().map(|h| h.join().unwrap()).collect()
        });
        assert!(found.iter().all(|c| Arc::ptr_eq(c, &found[0])));
        std::fs::remove_dir_all(&store).unwrap();
    }

    #[test]
    fn 登録と削除と読み込みが重なっても古いデータを返さない() {
        let tokenizer = Tokenizer::new().unwrap();
        let store = temporary_store("race");
        let mut collections = Collections::new(dataset(&["既定の文書"], &tokenizer));
        collections.set_max_loaded(2);
        collections.open_store(store.clone(), &tokenizer);
        let names = ["a", "b", "c", "d"];
        // 終わった登録(または削除)の回数。これより古いデータを返してはならない
        let done: [AtomicU64; 4] = Default::default();
        let running = AtomicU64::new(2);
        std::thread::scope(|scope| {
            for writer in 0..2 {
                let (collections, tokenizer, done, running) = (&collections, &tokenizer, &done, &running);
                scope.spawn(move || {
                    for version in 1..=60 {
                        for k in [writer, writer + 2] {
                            if version % 4 == 0 {
                                collections.delete(names[k]).unwrap();
                            } else {
                                let text = version.to_string();
                                collections.save(names[k], dataset(&[&text], tokenizer)).unwrap();
                            }
                            done[k].store(version, Ordering::SeqCst);
                        }
                    }
                    running.fetch_sub(1, Ordering::SeqCst);
                });
            }
            for reader in 0..4 {
                let (collections, tokenizer, done, running) = (&collections, &tokenizer, &done, &running);
                scope.spawn(move || {
                    let mut k = reader;
                    while running.load(Ordering::SeqCst) > 0 {
                        k = (k + 1) % names.len();
                        let finished = done[k].load(Ordering::SeqCst);
                        if let Some(found) = collections.get(names[k], tokenizer).unwrap() {
                            let version: u64 = found.dataset.texts[0].parse().unwrap();
                            assert!(version >= finished, "{version} < {finished}");
                        }
                        assert!(loaded(collections).len() <= 2);
                    }
                });
            }
        });
        std::fs::remove_dir_all(&store).unwrap();
    }

    #[test]
    fn 概要がないか古ければ作り直す() {
        let tokenizer = Tokenizer::new().unwrap();
        let store = temporary_store("report");
        // 手で置いたCSV(report.jsonがない)
        std::fs::create_dir_all(store.join("manual")).unwrap();
        std::fs::write(store.join("manual").join(FILE), "text\n犬が走る\n猫が鳴く\n鳥が飛ぶ\n").unwrap();
        let mut collections = Collections::new(dataset(&["既定の文書"], &tokenizer));
        assert!(collections.open_store(store.clone(), &tokenizer).is_empty());
        assert_eq!(collections.summary("manual").unwrap().documents, 3);
        assert!(store.join("manual").join(REPORT).is_file());

        // 更新日時の古いCSVで差し替えても気付く
        let csv = store.join("manual").join(FILE);
        std::fs::write(&csv, "text\n犬が走る\n").unwrap();
        let earlier = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
        std::fs::File::options().write(true).open(&csv).unwrap().set_modified(earlier).unwrap();
        let mut reopened = Collections::new(dataset(&["既定の文書"], &tokenizer));
        assert!(reopened.open_store(store.clone(), &tokenizer).is_empty());
        assert_eq!(reopened.summary("manual").unwrap().documents, 1);
        assert!(reopened.summary("manual").unwrap().report.get(STAMP).is_none(), "応答には含めない");

        // 起動した後の書き換えは、読み込んだときに概要へ反映する。次の起動では作り直さない
        std::fs::write(&csv, "text\n犬が走る\n猫が鳴く\n").unwrap();
        assert_eq!(reopened.get("manual", &tokenizer).unwrap().unwrap().dataset.texts.len(), 2);
        assert_eq!(reopened.summary("manual").unwrap().documents, 2);
        let directory = store.join("manual");
        assert!(read_report(&directory, Stamp::of(&directory)).is_some());

        // 前の版で保存した、latinTextのない概要も作り直す
        let path = directory.join(REPORT);
        let mut old: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        old.as_object_mut().unwrap().remove("latinText").unwrap();
        std::fs::write(&path, old.to_string()).unwrap();
        assert!(read_report(&directory, Stamp::of(&directory)).is_none());

        // 読み込めないCSVは飛ばす
        std::fs::create_dir_all(store.join("broken")).unwrap();
        std::fs::write(store.join("broken").join(FILE), "name\nだけ\n").unwrap();
        let mut third = Collections::new(dataset(&["既定の文書"], &tokenizer));
        let problems = third.open_store(store.clone(), &tokenizer);
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(problems[0].starts_with("brokenを読み込めません"));
        assert!(third.summary("broken").is_none());
        std::fs::remove_dir_all(&store).unwrap();
    }
}
