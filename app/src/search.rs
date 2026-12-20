//! TF-IDFによる類似文書の検索と、類似貢献度ベクトルの計算。

use std::collections::HashMap;

/// 類似の理由として返す単語の数
const TOP_WORDS: usize = 5;

/// 疎ベクトル。要素は(単語ID, 値)で、文書内で単語が最初に現れた順に並ぶ。
pub type Vector = Vec<(u32, f64)>;

/// 検索対象の全文書の単語出現回数。起動時に一度だけ作り、以後は読み取りだけに使う。
pub struct Index {
    ids: HashMap<String, u32>,
    words: Vec<String>,
    /// 単語ごとの文書頻度
    frequency: Vec<u32>,
    counts: Vec<Vector>,
}

/// 検索結果の1文書。
pub struct Hit {
    /// `None`はクエリ文書自身、`Some(i)`は検索対象の`i`番目の文書。
    pub document: Option<usize>,
    /// 説明語(類似貢献度が最大の単語)
    pub keyword: String,
    /// 説明語ごとに1から振る番号
    pub group: usize,
    /// クエリ文書とのコサイン類似度
    pub similarity: f64,
    /// 類似度への貢献が大きい単語と、類似度に占める割合。大きい順に並ぶ
    pub top_words: Vec<(String, f64)>,
    /// ノルム1に正規化した類似貢献度ベクトル
    pub contribution: Vector,
}

pub struct SearchResult {
    pub hits: Vec<Hit>,
    /// 単語IDの上限
    pub vocabulary: usize,
}

impl Index {
    /// `documents`は、単語を空白で区切った文書の並び。
    pub fn new<'a>(documents: impl IntoIterator<Item = &'a str>) -> Self {
        let mut index = Self {
            ids: HashMap::new(),
            words: Vec::new(),
            frequency: Vec::new(),
            counts: Vec::new(),
        };
        for document in documents {
            let (ids, words) = (&mut index.ids, &mut index.words);
            let count = count_words(document, |word| {
                *ids.entry(word.to_owned()).or_insert_with(|| {
                    words.push(word.to_owned());
                    words.len() as u32 - 1
                })
            });
            index.frequency.resize(index.words.len(), 0);
            for &(term, _) in &count {
                index.frequency[term as usize] += 1;
            }
            index.counts.push(count);
        }
        index
    }

    pub fn len(&self) -> usize {
        self.counts.len()
    }

    pub fn is_empty(&self) -> bool {
        self.counts.is_empty()
    }

    pub fn vocabulary(&self) -> usize {
        self.words.len()
    }

    /// 検索対象の全文書の、ノルム1に正規化したTF-IDFベクトル。
    ///
    /// クエリを含めずにIDFを計算するため、全文書に現れる単語の重みは0になる。
    pub fn document_vectors(&self) -> Vec<Vector> {
        let total = (self.counts.len() as f64).ln();
        let idf: Vec<f64> = self.frequency.iter().map(|&f| total - f64::from(f).ln()).collect();
        self.counts
            .iter()
            .map(|counts| {
                let mut vector: Vector = counts
                    .iter()
                    .map(|&(term, n)| (term, n * idf[term as usize]))
                    .filter(|&(_, weight)| weight > 0.0)
                    .collect();
                normalize(&mut vector);
                vector
            })
            .collect()
    }

    /// クエリ文書自身を含めて、類似度の高い順に最大`limit`件を返す。
    ///
    /// クエリ文書も1文書として数えてIDFを計算する。索引は書き換えないため、同時に呼び出せる。
    /// 特徴となる単語がクエリになければ、結果は0件になる。
    pub fn search(&self, query: &str, limit: usize) -> SearchResult {
        // 検索対象にない単語には、この検索の間だけ使うIDを振る
        let mut extra: Vec<String> = Vec::new();
        let query = count_words(query, |word| {
            self.ids.get(word).copied().unwrap_or_else(|| {
                let position = extra.iter().position(|w| w == word).unwrap_or_else(|| {
                    extra.push(word.to_owned());
                    extra.len() - 1
                });
                (self.words.len() + position) as u32
            })
        });
        let vocabulary = self.words.len() + extra.len();

        let mut frequency = self.frequency.clone();
        frequency.resize(vocabulary, 0);
        for &(term, _) in &query {
            frequency[term as usize] += 1;
        }
        let total = ((self.counts.len() + 1) as f64).ln();
        let idf: Vec<f64> = frequency.iter().map(|&f| total - f64::from(f).ln()).collect();
        let weigh = |counts: &Vector| {
            let mut vector: Vector =
                counts.iter().map(|&(term, n)| (term, n * idf[term as usize])).collect();
            normalize(&mut vector);
            vector
        };

        let query = weigh(&query);
        // クエリに含まれる単語について、クエリ内での位置と重みを引けるようにする
        let mut position = vec![usize::MAX; vocabulary];
        for (i, &(term, _)) in query.iter().enumerate() {
            position[term as usize] = i;
        }
        let vectors: Vec<Vector> =
            std::iter::once(query.clone()).chain(self.counts.iter().map(weigh)).collect();

        // 丸め誤差による順位の入れ替わりを避けるため、C版と同じくクエリの単語順に足す
        let mut scores: Vec<(usize, f64)> = Vec::new();
        for (document, vector) in vectors.iter().enumerate() {
            let mut common: Vec<(usize, f64)> = vector
                .iter()
                .map(|&(term, weight)| (position[term as usize], weight))
                .filter(|&(p, _)| p != usize::MAX)
                .collect();
            common.sort_unstable_by_key(|&(p, _)| p);
            let score = common.iter().fold(0.0, |sum, &(p, weight)| sum + query[p].1 * weight);
            if score > 0.0 {
                scores.push((document, score));
            }
        }
        // 同じ単語だけを持つ文書の類似度が、丸め誤差でクエリ文書をわずかに超えることがある。
        // クエリ文書(0番)は必ず先頭にする。安定ソートなので、同点は文書番号の小さい順に並ぶ
        scores.sort_by(|a, b| (b.0 == 0).cmp(&(a.0 == 0)).then(b.1.total_cmp(&a.1)));
        scores.truncate(limit);

        let mut groups: HashMap<u32, usize> = HashMap::new();
        let hits = scores
            .into_iter()
            .map(|(document, similarity)| {
                let raw: Vector = vectors[document]
                    .iter()
                    .map(|&(term, weight)| {
                        let p = position[term as usize];
                        let query_weight = if p == usize::MAX { 0.0 } else { query[p].1 };
                        (term, query_weight * weight)
                    })
                    .collect();
                let mut best = (0, 0.0);
                for &(term, value) in &raw {
                    if value > best.1 {
                        best = (term, value);
                    }
                }
                let next = groups.len() + 1;
                let group = *groups.entry(best.0).or_insert(next);
                let word = |term: u32| match self.words.get(term as usize) {
                    Some(word) => word.clone(),
                    None => extra[term as usize - self.words.len()].clone(),
                };
                let keyword = word(best.0);
                // 安定ソートなので、同点でも先頭は説明語と一致する
                let mut top: Vec<_> = raw.iter().filter(|(_, value)| *value > 0.0).collect();
                top.sort_by(|a, b| b.1.total_cmp(&a.1));
                let top_words = top
                    .into_iter()
                    .take(TOP_WORDS)
                    .map(|&(term, value)| (word(term), value / similarity))
                    .collect();
                // C版は中間ファイルに有効数字7桁で書き出していた。
                // 同点の判定が変わらないよう、ここでも同じ桁に丸める
                let mut contribution: Vector = raw
                    .into_iter()
                    .map(|(term, value)| (term, round_significant(value)))
                    .collect();
                normalize(&mut contribution);
                Hit {
                    document: document.checked_sub(1),
                    keyword,
                    group,
                    similarity,
                    top_words,
                    contribution,
                }
            })
            .collect();
        SearchResult { hits, vocabulary }
    }
}

fn count_words(document: &str, mut id: impl FnMut(&str) -> u32) -> Vector {
    let mut positions: HashMap<u32, usize> = HashMap::new();
    let mut counts: Vector = Vec::new();
    for word in document.split_ascii_whitespace() {
        let term = id(word);
        match positions.get(&term) {
            Some(&p) => counts[p].1 += 1.0,
            None => {
                positions.insert(term, counts.len());
                counts.push((term, 1.0));
            }
        }
    }
    counts
}

fn normalize(vector: &mut Vector) {
    let squared = vector.iter().fold(0.0, |sum, &(_, v)| sum + v * v);
    if squared > 0.0 {
        let scale = 1.0 / squared.sqrt();
        vector.iter_mut().for_each(|(_, v)| *v *= scale);
    }
}

/// C言語の`%e`と同じ、有効数字7桁への丸め。
fn round_significant(value: f64) -> f64 {
    if value == 0.0 {
        return 0.0;
    }
    format!("{value:.6e}").parse().expect("指数表記の数値は必ず解釈できる")
}

/// 2文書の類似貢献度ベクトルのコサイン類似度。
pub fn cosine(a: &Vector, b: &Vector) -> f64 {
    let weights: HashMap<u32, f64> = a.iter().copied().collect();
    b.iter().fold(0.0, |sum, (term, weight)| sum + weights.get(term).unwrap_or(&0.0) * weight)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn index() -> Index {
        Index::new(["犬 が 走る", "猫 が 走る", "車 が 走る 走る", "犬 が 鳴く"])
    }

    #[test]
    fn クエリ自身が先頭になり無関係な文書は含まない() {
        let result = index().search("犬 が 鳴く", 10);
        let documents: Vec<_> = result.hits.iter().map(|h| h.document).collect();
        assert_eq!(documents, [None, Some(3), Some(0)]);
    }

    #[test]
    fn 同じ単語だけの文書があってもクエリ自身が先頭になる() {
        // 並び順の違いによる丸め誤差で、文書の類似度がクエリ文書自身をわずかに超える組み合わせ
        let index = Index::new(["牛 猫 犬 犬 馬", "車"]);
        let hits = index.search("犬 犬 猫 馬 牛", 10).hits;
        assert!(hits[1].similarity > hits[0].similarity);
        assert_eq!(hits[0].document, None);
        // 件数を絞っても、クエリ文書が外れない
        assert_eq!(index.search("犬 犬 猫 馬 牛", 1).hits[0].document, None);
    }

    #[test]
    fn 貢献の大きい単語は説明語から始まり割合の合計が1になる() {
        let result = index().search("犬 が 鳴く", 10);
        assert!((result.hits[0].similarity - 1.0).abs() < 1e-12);
        for hit in &result.hits {
            assert_eq!(hit.top_words[0].0, hit.keyword);
            assert!(hit.top_words.is_sorted_by(|a, b| a.1 >= b.1));
            // 共通する単語は5語以下なので、すべて含まれる
            let total: f64 = hit.top_words.iter().map(|(_, share)| share).sum();
            assert!((total - 1.0).abs() < 1e-12);
        }
        assert_eq!(result.hits[2].top_words.len(), 1);
    }

    #[test]
    fn 検索対象にない単語だけのクエリでも動く() {
        let result = index().search("飛行機 飛行機", 10);
        assert_eq!(result.hits.len(), 1);
        assert_eq!(result.hits[0].keyword, "飛行機");
    }

    #[test]
    fn 特徴のないクエリは0件になる() {
        assert!(index().search("", 10).hits.is_empty());
        assert!(index().search("が", 10).hits.is_empty());
    }

    #[test]
    fn コサイン類似度は単語の並び順に依存しない() {
        let a = vec![(2, 0.6), (0, 0.8)];
        let b = vec![(0, 0.8), (2, 0.6)];
        assert!((cosine(&a, &b) - 1.0).abs() < 1e-12);
    }
}
