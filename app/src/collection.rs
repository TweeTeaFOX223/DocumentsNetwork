//! 検索対象のデータの集まり(コレクション)。
//!
//! 起動時に`--data`から読み込んだデータを`default`とし、APIでは変更できないようにする。
//! APIで登録したデータは、保存先のフォルダ(既定は`0_collections`)に
//! `<名前>/documents.csv`として保存し、次に起動したときにも読み込む。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};

use crate::dataset::Dataset;
use crate::overview::MapCache;
use crate::tokenizer::Tokenizer;

/// `--data`から読み込んだコレクションの名前
pub const DEFAULT: &str = "default";
/// 保存先のフォルダで、1つのコレクションの文書を書くファイル
pub const FILE: &str = "documents.csv";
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

pub struct Collections {
    items: RwLock<BTreeMap<String, Arc<Collection>>>,
    /// APIで登録したデータの保存先。`None`ならAPIでは登録できない
    store: Option<PathBuf>,
    /// 登録と削除を1つずつ行い、保存先のファイルを同時に書き換えないようにする
    writing: Mutex<()>,
}

impl Collections {
    pub fn new(default: Dataset) -> Self {
        let collection = Collection {
            name: DEFAULT.to_owned(),
            dataset: default,
            map: MapCache::default(),
            read_only: true,
        };
        Self {
            items: RwLock::new(BTreeMap::from([(DEFAULT.to_owned(), Arc::new(collection))])),
            store: None,
            writing: Mutex::new(()),
        }
    }

    /// 保存先を決め、保存してあるコレクションを読み込む。
    ///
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
        for (name, directory) in directories {
            if check_name(&name).is_err() || !directory.join(FILE).is_file() {
                continue;
            }
            match Dataset::load(&directory.join(FILE), tokenizer) {
                Ok(dataset) => {
                    self.insert(&name, dataset);
                }
                Err(message) => problems.push(format!("{name}を読み込めません: {message}")),
            }
        }
        self.store = Some(store);
        problems
    }

    pub fn store(&self) -> Option<&Path> {
        self.store.as_deref()
    }

    pub fn get(&self, name: &str) -> Option<Arc<Collection>> {
        self.items.read().unwrap_or_else(|e| e.into_inner()).get(name).cloned()
    }

    /// 名前の順。`default`も含む。
    pub fn list(&self) -> Vec<Arc<Collection>> {
        self.items.read().unwrap_or_else(|e| e.into_inner()).values().cloned().collect()
    }

    /// 検索中の要求は古いデータで続き、次の要求から新しいデータを使う。
    fn insert(&self, name: &str, dataset: Dataset) -> Option<Arc<Collection>> {
        let collection =
            Collection { name: name.to_owned(), dataset, map: MapCache::default(), read_only: false };
        self.items
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .insert(name.to_owned(), Arc::new(collection))
    }

    /// 保存先に書き込んでから、検索に使うデータを差し替える。
    pub fn save(&self, name: &str, dataset: Dataset) -> Result<Saved, Refused> {
        let directory = self.writable(name)?;
        let _writing = self.writing.lock().unwrap_or_else(|e| e.into_inner());
        std::fs::create_dir_all(&directory).map_err(|e| {
            Refused::Failed(format!("{}を作れません: {e}", directory.display()))
        })?;
        dataset.save_csv(&directory.join(FILE)).map_err(Refused::Failed)?;
        Ok(match self.insert(name, dataset) {
            Some(_) => Saved::Replaced,
            None => Saved::Created,
        })
    }

    /// 保存先から削除し、検索に使えないようにする。
    pub fn delete(&self, name: &str) -> Result<(), Refused> {
        let directory = self.writable(name)?;
        let _writing = self.writing.lock().unwrap_or_else(|e| e.into_inner());
        if self.get(name).is_none() {
            return Err(Refused::NotFound);
        }
        if directory.exists() {
            std::fs::remove_dir_all(&directory).map_err(|e| {
                Refused::Failed(format!("{}を削除できません: {e}", directory.display()))
            })?;
        }
        self.items.write().unwrap_or_else(|e| e.into_inner()).remove(name);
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

    #[test]
    fn 保存したデータを次の起動で読み込む() {
        let tokenizer = Tokenizer::new().unwrap();
        let store =
            std::env::temp_dir().join(format!("documents-network-store-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&store);

        let mut collections = Collections::new(dataset(&["既定の文書"], &tokenizer));
        assert_eq!(collections.save("news", dataset(&["犬"], &tokenizer)), Err(Refused::NoStore));
        assert!(collections.open_store(store.clone(), &tokenizer).is_empty());
        let texts = ["犬が走る、\r\n\"速い\"", "猫が鳴く"];
        assert_eq!(collections.save("news", dataset(&texts, &tokenizer)), Ok(Saved::Created));
        assert_eq!(collections.save("news", dataset(&texts, &tokenizer)), Ok(Saved::Replaced));
        assert_eq!(collections.save("default", dataset(&texts, &tokenizer)), Err(Refused::ReadOnly));
        assert!(matches!(collections.save("News", dataset(&texts, &tokenizer)), Err(Refused::InvalidName(_))));

        let mut reopened = Collections::new(dataset(&["既定の文書"], &tokenizer));
        assert!(reopened.open_store(store.clone(), &tokenizer).is_empty());
        let news = reopened.get("news").unwrap();
        assert_eq!(news.dataset.texts, texts);
        assert_eq!(news.dataset.names, ["d0", "d1"]);
        assert_eq!(news.dataset.categories.as_deref().unwrap(), ["分類", ""]);
        assert!(!news.read_only);
        let names: Vec<String> = reopened.list().iter().map(|c| c.name.clone()).collect();
        assert_eq!(names, ["default", "news"]);

        assert_eq!(reopened.delete("news"), Ok(()));
        assert_eq!(reopened.delete("news"), Err(Refused::NotFound));
        assert_eq!(reopened.delete("default"), Err(Refused::ReadOnly));
        assert!(!store.join("news").exists());
        std::fs::remove_dir_all(&store).unwrap();
    }
}
