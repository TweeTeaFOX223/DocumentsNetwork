//! 文章の意味の近さ(論文外の追加機能)。
//!
//! 単語の断片ごとに決まったベクトルを足し合わせるモデル(StaticEmbedding)を使う。
//! 足し算だけで文章のベクトルを作るため、コサイン類似度を、クエリ文書の単語ごとの貢献に正確に分けられる。
//! モデルは同梱せず、起動時に`--embedding`で指定したフォルダから読み込む。

use std::collections::HashMap;
use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::Path;

use serde_json::Value;
use unicode_normalization::UnicodeNormalization;

use crate::search::Index;

/// 使う次元の数。先頭だけを使っても精度が落ちにくいように学習されたモデル(Matryoshka)を前提にする
const DIMENSIONS: usize = 256;
/// 語彙にない文字の点数。語彙の最小の点数から引く値(SentencePieceと同じ)
const UNKNOWN_PENALTY: f64 = 10.0;

/// 単語の断片のベクトルの表。
pub struct Embedding {
    /// 単語の断片の番号と、出やすさの対数
    pieces: HashMap<String, (u32, f64)>,
    table: Vec<f32>,
    /// 最も長い断片の文字数
    longest: usize,
    unknown: f64,
}

/// ある検索対象の全文書の、意味のベクトル。
#[derive(Clone, Copy)]
pub struct Semantic<'a> {
    embedding: &'a Embedding,
    documents: &'a [f32],
}

/// クエリ文書のベクトル。
pub struct QueryVector {
    /// クエリ文書の単語ごとのベクトル。合計の長さが1になるように縮めてある
    words: Vec<Vec<f32>>,
    total: Vec<f32>,
}

impl Embedding {
    /// `tokenizer.json`と`model.safetensors`のあるフォルダを読み込む。
    pub fn load(directory: &Path) -> Result<Self, String> {
        let path = directory.join("tokenizer.json");
        let bytes = std::fs::read(&path).map_err(|e| format!("{}を読み込めません: {e}", path.display()))?;
        let json: Value =
            serde_json::from_slice(&bytes).map_err(|e| format!("{}の形式が正しくありません: {e}", path.display()))?;
        let pieces = pieces(&json["model"]).ok_or_else(|| {
            format!("{}は対応していない形式です。Unigramのモデルを指定してください。", path.display())
        })?;
        let path = directory.join("model.safetensors");
        let table = read_table(&path, pieces.len()).map_err(|e| format!("{}を読み込めません: {e}", path.display()))?;
        Ok(Self::new(pieces, table))
    }

    fn new(pieces: HashMap<String, (u32, f64)>, table: Vec<f32>) -> Self {
        let longest = pieces.keys().map(|piece| piece.chars().count()).max().unwrap_or(0);
        let unknown = pieces.values().map(|&(_, score)| score).fold(0.0, f64::min) - UNKNOWN_PENALTY;
        Self { pieces, table, longest, unknown }
    }

    /// 単語を、点数の合計が最大になる断片に分ける。語彙にない文字は飛ばす。
    fn split(&self, word: &str) -> Vec<u32> {
        let word: Vec<char> = word.nfkc().flat_map(char::to_lowercase).collect();
        // 文字の位置ごとに、そこまでの点数、最後の断片の始まりと番号
        let mut best = vec![(f64::NEG_INFINITY, 0, None); word.len() + 1];
        best[0].0 = 0.0;
        for end in 1..=word.len() {
            for start in end.saturating_sub(self.longest.max(1))..end {
                let piece: String = word[start..end].iter().collect();
                let (id, score) = match self.pieces.get(&piece) {
                    Some(&(id, score)) => (Some(id), score),
                    None if end - start == 1 => (None, self.unknown),
                    None => continue,
                };
                let score = best[start].0 + score;
                if score > best[end].0 {
                    best[end] = (score, start, id);
                }
            }
        }
        let mut pieces = Vec::new();
        let mut end = word.len();
        while end > 0 {
            let (_, start, id) = best[end];
            pieces.extend(id);
            end = start;
        }
        pieces
    }

    fn add(&self, piece: u32, count: f32, vector: &mut [f32]) {
        let row = &self.table[piece as usize * DIMENSIONS..][..DIMENSIONS];
        vector.iter_mut().zip(row).for_each(|(v, r)| *v += count * r);
    }

    /// 検索対象の全文書のベクトル。長さは1にそろえる。
    pub fn documents(&self, index: &Index) -> Vec<f32> {
        let words: Vec<Vec<u32>> = index.words().iter().map(|word| self.split(word)).collect();
        let counts = index.counts();
        let threads = std::thread::available_parallelism().map_or(1, |c| c.get());
        let size = counts.len().div_ceil(threads).max(1);
        let mut vectors = vec![0.0; counts.len() * DIMENSIONS];
        std::thread::scope(|scope| {
            for (counts, vectors) in counts.chunks(size).zip(vectors.chunks_mut(size * DIMENSIONS)) {
                let words = &words;
                scope.spawn(move || {
                    for (counts, vector) in counts.iter().zip(vectors.chunks_mut(DIMENSIONS)) {
                        for &(term, count) in counts {
                            for &piece in &words[term as usize] {
                                self.add(piece, count as f32, vector);
                            }
                        }
                        let length = dot(vector, vector).sqrt() as f32;
                        if length > 0.0 {
                            vector.iter_mut().for_each(|v| *v /= length);
                        }
                    }
                });
            }
        });
        vectors
    }
}

impl<'a> Semantic<'a> {
    /// `documents`は、同じ`embedding`の[`Embedding::documents`]の結果。
    pub fn new(embedding: &'a Embedding, documents: &'a [f32]) -> Self {
        Self { embedding, documents }
    }

    /// `words`は、クエリ文書の単語と回数。
    pub fn query<'w>(&self, words: impl Iterator<Item = (&'w str, f64)>) -> QueryVector {
        let mut words: Vec<Vec<f32>> = words
            .map(|(word, count)| {
                let mut vector = vec![0.0; DIMENSIONS];
                for piece in self.embedding.split(word) {
                    self.embedding.add(piece, count as f32, &mut vector);
                }
                vector
            })
            .collect();
        let mut total = vec![0.0f32; DIMENSIONS];
        for word in &words {
            total.iter_mut().zip(word).for_each(|(t, v)| *t += v);
        }
        let length = dot(&total, &total).sqrt() as f32;
        if length > 0.0 {
            words.iter_mut().flatten().chain(&mut total).for_each(|v| *v /= length);
        }
        QueryVector { words, total }
    }

    fn document(&self, document: usize) -> &[f32] {
        &self.documents[document * DIMENSIONS..][..DIMENSIONS]
    }

    /// クエリ文書とのコサイン類似度。
    pub fn similarity(&self, query: &QueryVector, document: usize) -> f64 {
        dot(&query.total, self.document(document))
    }

    /// コサイン類似度を、クエリ文書の単語ごとに分けた値。`None`はクエリ文書自身との類似度。
    pub fn contributions(&self, query: &QueryVector, document: Option<usize>) -> Vec<f64> {
        let other = document.map_or(query.total.as_slice(), |d| self.document(d));
        query.words.iter().map(|word| dot(word, other)).collect()
    }
}

fn dot(a: &[f32], b: &[f32]) -> f64 {
    // 8個ずつ足すと、コンパイラがまとめて計算する命令を使える
    let mut sums = [0.0f32; 8];
    for (a, b) in a.chunks_exact(8).zip(b.chunks_exact(8)) {
        for i in 0..8 {
            sums[i] += a[i] * b[i];
        }
    }
    sums.iter().map(|&s| f64::from(s)).sum()
}

/// `tokenizer.json`の`model`から、単語の断片の番号と点数を読む。
fn pieces(model: &Value) -> Option<HashMap<String, (u32, f64)>> {
    if model["type"] != "Unigram" {
        return None;
    }
    let vocabulary = model["vocab"].as_array().filter(|v| !v.is_empty())?;
    let mut pieces = HashMap::with_capacity(vocabulary.len());
    for (i, entry) in vocabulary.iter().enumerate() {
        pieces.insert(entry[0].as_str()?.to_owned(), (u32::try_from(i).ok()?, entry[1].as_f64()?));
    }
    Some(pieces)
}

/// safetensorsのファイルから、行列の各行の先頭`DIMENSIONS`列を読む。
fn read_table(path: &Path, minimum_rows: usize) -> Result<Vec<f32>, String> {
    let file = File::open(path).map_err(|e| e.to_string())?;
    let size = file.metadata().map_err(|e| e.to_string())?.len();
    let mut reader = BufReader::with_capacity(1 << 20, file);
    let mut length = [0; 8];
    reader.read_exact(&mut length).map_err(|e| e.to_string())?;
    let length = u64::from_le_bytes(length);
    if length > size.min(1 << 20) {
        return Err("safetensorsの形式ではありません".to_owned());
    }
    let mut header = vec![0; length as usize];
    reader.read_exact(&mut header).map_err(|e| e.to_string())?;
    let header: Value = serde_json::from_slice(&header).map_err(|e| e.to_string())?;
    let tensor = &header["embedding.weight"];
    let number = |value: &Value| value.as_u64().and_then(|v| usize::try_from(v).ok());
    let (Some(rows), Some(columns), Some(start)) =
        (number(&tensor["shape"][0]), number(&tensor["shape"][1]), tensor["data_offsets"][0].as_u64())
    else {
        return Err("embedding.weightの行列がありません".to_owned());
    };
    if tensor["dtype"] != "F32" || columns < DIMENSIONS || rows < minimum_rows {
        return Err(format!(
            "対応していない行列です。32ビットの小数で、{DIMENSIONS}列以上、{minimum_rows}行以上のものを指定してください"
        ));
    }
    let needed = (rows as u64)
        .checked_mul(columns as u64)
        .and_then(|cells| cells.checked_mul(4)?.checked_add(start)?.checked_add(8 + length));
    if needed.is_none_or(|needed| needed > size) {
        return Err("ファイルが途中で切れています。ダウンロードし直してください".to_owned());
    }
    reader.seek(SeekFrom::Start(8 + length + start)).map_err(|e| e.to_string())?;
    let mut table = Vec::with_capacity(rows * DIMENSIONS);
    let mut row = vec![0; columns * 4];
    for _ in 0..rows {
        reader.read_exact(&mut row).map_err(|e| e.to_string())?;
        table.extend(row[..DIMENSIONS * 4].chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])));
    }
    if table.iter().any(|v| !v.is_finite()) {
        return Err("数値ではない値が含まれています".to_owned());
    }
    Ok(table)
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::search::{Options, Ranking};

    /// 「スマホ」と「携帯」が近く、「料理」が遠い小さなモデル。
    pub fn embedding() -> Embedding {
        let words = [("スマホ", [1.0, 0.1]), ("携帯", [0.9, 0.2]), ("電話", [0.8, 0.0]), ("料理", [0.0, 1.0]), ("携", [0.0, 0.0])];
        let mut table = vec![0.0; words.len() * DIMENSIONS];
        for (i, (_, vector)) in words.iter().enumerate() {
            table[i * DIMENSIONS..][..2].copy_from_slice(vector);
        }
        let pieces = words.iter().enumerate().map(|(i, (word, _))| ((*word).to_owned(), (i as u32, -5.0))).collect();
        Embedding::new(pieces, table)
    }

    #[test]
    fn 単語を断片に分けて語彙にない文字は飛ばす() {
        let embedding = embedding();
        assert_eq!(embedding.split("携帯電話"), [2, 1]);
        assert_eq!(embedding.split("ｽﾏﾎ"), [0], "半角カナは全角にそろえる");
        assert_eq!(embedding.split("新携帯"), [1]);
        assert!(embedding.split("").is_empty());
    }

    #[test]
    fn 同じ単語がなくても意味の近い文書が見つかり理由を示せる() {
        let index = Index::new(["携帯 電話", "料理", "車"]);
        let embedding = embedding();
        let documents = embedding.documents(&index);
        let options = Options {
            ranking: Ranking::Hybrid,
            semantic: Some(Semantic::new(&embedding, &documents)),
            ..Default::default()
        };
        assert_eq!(index.search_with("スマホ", 10, &Options { ranking: Ranking::Bm25, ..Default::default() }).hits.len(), 1);
        let hits = index.search_with("スマホ", 10, &options).hits;
        assert_eq!(hits[1].document, Some(0));
        assert_eq!(hits[1].top_words, [("スマホ".to_owned(), 1.0)]);
        assert!(hits.iter().skip(1).all(|hit| hit.similarity <= 1.0));
    }

    #[test]
    fn 単語ごとの貢献の合計は類似度になる() {
        let index = Index::new(["携帯 電話 料理", "料理"]);
        let embedding = embedding();
        let documents = embedding.documents(&index);
        let semantic = Semantic::new(&embedding, &documents);
        let query = semantic.query([("スマホ", 2.0), ("料理", 1.0), ("車", 1.0)].into_iter());
        for document in 0..2 {
            let sum: f64 = semantic.contributions(&query, Some(document)).iter().sum();
            assert!((sum - semantic.similarity(&query, document)).abs() < 1e-6);
        }
        assert!((semantic.contributions(&query, None).iter().sum::<f64>() - 1.0).abs() < 1e-6);
    }

    #[test]
    fn 壊れたモデルは理由を示して断る() {
        let directory = std::env::temp_dir().join(format!("documents-network-embedding-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let load = || Embedding::load(&directory).err().unwrap();
        assert!(load().contains("tokenizer.json"));
        std::fs::write(directory.join("tokenizer.json"), r#"{"model":{"type":"BPE","vocab":{}}}"#).unwrap();
        assert!(load().contains("Unigram"));
        std::fs::write(directory.join("tokenizer.json"), r#"{"model":{"type":"Unigram","vocab":[["犬",-1.0]]}}"#).unwrap();
        for (header, expected) in [
            (r#"{}"#, "embedding.weight"),
            (r#"{"embedding.weight":{"dtype":"F16","shape":[1,256],"data_offsets":[0,512]}}"#, "対応していない"),
            (r#"{"embedding.weight":{"dtype":"F32","shape":[1,256],"data_offsets":[0,1024]}}"#, "途中で切れて"),
        ] {
            let mut bytes = (header.len() as u64).to_le_bytes().to_vec();
            bytes.extend(header.as_bytes());
            std::fs::write(directory.join("model.safetensors"), bytes).unwrap();
            assert!(load().contains(expected), "{}", load());
        }
        std::fs::write(directory.join("model.safetensors"), [255; 20]).unwrap();
        assert!(load().contains("safetensorsの形式"));
        std::fs::remove_dir_all(&directory).unwrap();
    }
}
