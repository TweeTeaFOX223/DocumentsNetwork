//! 類似文書の検索と、類似貢献度ベクトルの計算。
//!
//! 論文の方法はTF-IDFのコサイン類似度。BM25と、BM25に意味の近さを加えた計算は論文にない追加の方法で、
//! どちらも類似度を単語ごとの貢献の合計に分けられるため、説明語とグラフの作り方は論文と同じにできる。

use std::collections::{BTreeMap, HashMap, HashSet};

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::semantic::Semantic;
use crate::split::Topic;

/// 類似の理由として返す単語の数
const TOP_WORDS: usize = 5;
/// クエリ文書の単語として返す数の上限
const QUERY_WORDS: usize = 20;
/// BM25の定数。広く使われている値で、付属のデータに合わせた調整はしていない
const K1: f64 = 1.2;
const B: f64 = 0.75;
/// クエリ文書で繰り返された単語の重みを抑える定数。これがないと、長い文書をクエリにしたときに、
/// 何度も出る「約」のような単語に説明語が偏る。検索の精度はほとんど変わらない
const K3: f64 = 1.2;
/// `HYBRID`で、意味の近さに掛ける重み(BM25には残りを掛ける)。
/// 0.15〜0.85を試し、短い文章でも長い文章でもBM25とほぼ同じか良くなる値にした
const SEMANTIC_WEIGHT: f64 = 0.3;
/// `Options::distinct_keywords`で、検索結果に共通する単語の点数を下げる強さ。
/// 大きいほど偏りが減る。0.5なら、説明語と根拠の文の一致をほぼ保てた
const DISTINCT_POWER: f64 = 0.5;
/// 同じ設定で、まとめて選ぶ単語の数。画面で色を付ける分類の数に合わせる
const COLORS: usize = 7;
/// 同じ設定で、割り当てを見直す回数の上限
const ASSIGN_ROUNDS: usize = 30;
/// 同じ設定で、選んだ単語を説明語にするために必要な、最大の単語の貢献度に対する割合
const MIN_SHARE: f64 = 0.5;

/// 順位の計算方法。論文の方法は`TFIDF`。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize, ToSchema)]
#[serde(rename_all = "UPPERCASE")]
pub enum Ranking {
    /// TF-IDFのコサイン類似度
    #[default]
    Tfidf,
    /// BM25(論文外)。類似度は、点数を理論上の最大値で割った値
    Bm25,
    /// BM25と、文章の意味の近さの合計(論文外)。起動時に`--embedding`でモデルを指定したときだけ使える
    Hybrid,
}

impl Ranking {
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "TFIDF" => Some(Self::Tfidf),
            "BM25" => Some(Self::Bm25),
            "HYBRID" => Some(Self::Hybrid),
            _ => None,
        }
    }
}

/// 検索の条件。既定は論文の方法。
#[derive(Default)]
pub struct Options<'a> {
    pub ranking: Ranking,
    /// クエリ文書の単語の重みに掛ける倍率。0なら、その単語を使わない。ない単語は1
    pub weights: HashMap<String, f64>,
    /// 結果に含めない文書(0始まり)
    pub exclude: Option<usize>,
    /// 色の偏りが減るように、図全体の説明語をまとめて選ぶ(論文にない追加の処理)
    pub distinct_keywords: bool,
    /// 線を結ぶときに、類似貢献度に加えて、クエリ文書によらない通常の類似度も使う(論文にない追加の処理)
    pub blend_similarity: bool,
    /// `Hybrid`で使う、全文書の意味のベクトル
    pub semantic: Option<Semantic<'a>>,
}

/// 疎ベクトル。要素は(単語ID, 値)で、文書内で単語が最初に現れた順に並ぶ。
pub type Vector = Vec<(u32, f64)>;

/// 検索対象の全文書の単語出現回数。起動時に一度だけ作り、以後は読み取りだけに使う。
pub struct Index {
    ids: HashMap<String, u32>,
    words: Vec<String>,
    /// 単語ごとの文書頻度
    frequency: Vec<u32>,
    counts: Vec<Vector>,
    /// 文書ごとの単語の数
    lengths: Vec<f64>,
}

/// 検索結果の1文書。
pub struct Hit {
    /// `None`はクエリ文書自身、`Some(i)`は検索対象の`i`番目の文書。
    pub document: Option<usize>,
    /// 説明語(類似貢献度が最大の単語)。`Options::distinct_keywords`では、2番目以降の単語になることがある
    pub keyword: String,
    /// 説明語ごとに1から振る番号
    pub group: usize,
    /// クエリ文書との類似度。TF-IDFではコサイン類似度。クエリ文書自身は1
    pub similarity: f64,
    /// 類似度への貢献が大きい単語と、類似度に占める割合。大きい順に並ぶ
    pub top_words: Vec<(String, f64)>,
    /// ノルム1に正規化した類似貢献度ベクトル
    pub contribution: Vector,
    /// この文書を見つけた話題の番号(`SearchResult::topics`での順番)。話題に分けていなければ`None`
    pub topic: Option<usize>,
}

pub struct SearchResult {
    pub hits: Vec<Hit>,
    /// クエリ文書の単語と、重みに占める割合。大きい順に並ぶ。`Options::weights`を反映する前の値
    pub query_words: Vec<(String, f64)>,
    /// 単語IDの上限
    pub vocabulary: usize,
    /// `Options::blend_similarity`で使う、検索結果の順に並ぶTF-IDFベクトル(ノルム1)
    pub ordinary: Option<Vec<Vector>>,
    /// クエリ文書を分けた話題と、その話題で重みの大きい単語。話題ごとの検索をしていなければ空
    pub topics: Vec<(Topic, Vec<(String, f64)>)>,
}

/// 順位が決まり、説明語をまだ選んでいない検索結果。
struct Ranked {
    scored: Vec<Scored>,
    query_words: Vec<(String, f64)>,
    /// 検索対象にない、クエリ文書の単語。IDは語彙の続きの番号
    extra: Vec<String>,
}

impl SearchResult {
    /// どの文書を線で結ぶかを決めるベクトル(ノルム1)と、単語IDの上限。
    ///
    /// 論文の方法では類似貢献度。`ordinary`があれば、単語IDをずらしてつなげる。
    /// このベクトルのコサイン類似度は、類似貢献度と通常の類似度の平均になる。
    pub fn links(&self) -> (Vec<Vector>, usize) {
        let contributions = self.hits.iter().map(|hit| &hit.contribution);
        let Some(ordinary) = &self.ordinary else {
            return (contributions.cloned().collect(), self.vocabulary);
        };
        let offset = self.vocabulary as u32;
        let half = 0.5f64.sqrt();
        let join = |(contribution, ordinary): (&Vector, &Vector)| {
            let ordinary = ordinary.iter().map(|&(term, value)| (term + offset, value));
            contribution.iter().copied().chain(ordinary).map(|(term, value)| (term, value * half)).collect()
        };
        (contributions.zip(ordinary).map(join).collect(), 2 * self.vocabulary)
    }
}

/// 検索結果の全体で、類似貢献度が少数の単語に集まる程度。
///
/// どちらの累積も、検索結果での平均が大きい単語から順に足した値で、`[s - 1]`が上位`s`語の合計。最後は1になる。
pub struct Concentration {
    /// クエリ文書自身を含む、検索結果の文書の数
    pub documents: usize,
    /// 研究の手法(類似貢献度)の累積
    pub proposed: Vec<f64>,
    /// 比較法(クエリ文書を考えず、文書のTF-IDFベクトルの各要素の2乗を使う)の累積
    pub baseline: Vec<f64>,
    /// 類似貢献度の平均が大きい単語と、その平均
    pub words: Vec<(String, f64)>,
}

impl Index {
    /// `documents`は、単語を空白で区切った文書の並び。
    pub fn new<'a>(documents: impl IntoIterator<Item = &'a str>) -> Self {
        let mut index = Self {
            ids: HashMap::new(),
            words: Vec::new(),
            frequency: Vec::new(),
            counts: Vec::new(),
            lengths: Vec::new(),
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
            index.lengths.push(count.iter().map(|(_, n)| n).sum());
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

    /// 単語のID。検索対象にない単語は`None`。
    pub(crate) fn term(&self, word: &str) -> Option<u32> {
        self.ids.get(word).copied()
    }

    /// 単語IDの順に並ぶ、全単語。
    pub(crate) fn words(&self) -> &[String] {
        &self.words
    }

    /// 全文書の単語出現回数。
    pub(crate) fn counts(&self) -> &[Vector] {
        &self.counts
    }

    /// 文書の単語を空白で区切ったもの。同じ単語はまとめてあるが、検索の結果は元の文書と変わらない。
    pub(crate) fn text(&self, document: usize) -> String {
        let words = self.counts[document].iter();
        words
            .flat_map(|&(term, count)| std::iter::repeat_n(self.words[term as usize].as_str(), count as usize))
            .collect::<Vec<_>>()
            .join(" ")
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

    /// 論文の方法(TF-IDF)で検索する。条件を変えるときは[`Index::search_with`]を使う。
    pub fn search(&self, query: &str, limit: usize) -> SearchResult {
        self.search_with(query, limit, &Options::default())
    }

    /// クエリ文書自身を含めて、類似度の高い順に最大`limit`件を返す。
    ///
    /// クエリ文書も1文書として数えてIDFを計算する。索引は書き換えないため、同時に呼び出せる。
    /// 特徴となる単語がクエリになければ、結果は0件になる。
    pub fn search_with(&self, query: &str, limit: usize, options: &Options) -> SearchResult {
        self.finish(query, self.rank(query, limit, options), options)
    }

    /// 話題ごとに検索し、結果を1件ずつ交互に並べる。同じ文書は、先に出た方だけを残す。
    ///
    /// 類似度と類似貢献度は、その文書を見つけた話題の文章だけで計算した値になる。`query`は文章全体で、
    /// クエリ文書自身の特徴に使う。話題が1つなら、[`Index::search_with`]と同じ結果になる。
    pub fn search_topics(&self, query: &str, topics: Vec<Topic>, limit: usize, options: &Options) -> SearchResult {
        let mut whole = self.rank(query, if topics.len() > 1 { 1 } else { limit }, options);
        if topics.len() < 2 {
            let words = whole.query_words.clone();
            let mut result = self.finish(query, whole, options);
            result.hits.iter_mut().skip(1).for_each(|hit| hit.topic = Some(0));
            result.topics = topics.into_iter().map(|topic| (topic, words.clone())).collect();
            return result;
        }
        let mut words = Vec::new();
        let mut columns = Vec::new();
        for topic in &topics {
            let Ranked { scored, query_words, extra } = self.rank(&topic.words, limit, options);
            words.push(query_words);
            // 検索対象にない単語のIDは検索ごとに違うため、文章全体での番号にそろえる
            let ids: Vec<u32> = extra
                .into_iter()
                .map(|word| {
                    let position = whole.extra.iter().position(|w| *w == word).unwrap_or_else(|| {
                        whole.extra.push(word);
                        whole.extra.len() - 1
                    });
                    (self.words.len() + position) as u32
                })
                .collect();
            let documents = scored.into_iter().filter(|scored| scored.document.is_some());
            columns.push(documents.map(move |mut scored| {
                for (term, _) in &mut scored.raw {
                    if let Some(extra) = (*term as usize).checked_sub(self.words.len()) {
                        *term = ids[extra];
                    }
                }
                scored
            }));
        }
        let mut seen = HashSet::new();
        let mut found = Vec::new();
        let mut is_left = true;
        while is_left && whole.scored.len() < limit {
            is_left = false;
            for (topic, column) in columns.iter_mut().enumerate() {
                let next = column.find(|scored| seen.insert(scored.document));
                if let Some(scored) = next.filter(|_| whole.scored.len() < limit) {
                    whole.scored.push(scored);
                    found.push(topic);
                    is_left = true;
                }
            }
        }
        let mut result = self.finish(query, whole, options);
        // クエリ文書に特徴のある単語がなければ、先頭のクエリ文書も結果に含まれない
        let own = result.hits.len() - found.len();
        result.hits.iter_mut().skip(own).zip(found).for_each(|(hit, topic)| hit.topic = Some(topic));
        result.topics = topics.into_iter().zip(words).collect();
        result
    }

    /// 説明語と、グラフに使うベクトルを加える。
    fn finish(&self, query: &str, ranked: Ranked, options: &Options) -> SearchResult {
        let Ranked { scored, query_words, extra } = ranked;
        let word = |term: u32| match self.words.get(term as usize) {
            Some(word) => word.as_str(),
            None => extra[term as usize - self.words.len()].as_str(),
        };
        let mut result = SearchResult {
            hits: hits(scored, options.distinct_keywords, &word),
            query_words,
            vocabulary: self.words.len() + extra.len(),
            ordinary: None,
            topics: Vec::new(),
        };
        if options.blend_similarity {
            let (query, _) = self.count_query(query);
            let mut idf = self.idf_with_query(&query, result.vocabulary);
            // 利用者が使わないことにした単語は、文書同士の比較にも使わない
            for (word, _) in options.weights.iter().filter(|(_, &weight)| weight == 0.0) {
                if let Some(&term) = self.ids.get(word.as_str()) {
                    idf[term as usize] = 0.0;
                }
            }
            let counts = |hit: &Hit| hit.document.map_or(&query, |document| &self.counts[document]);
            result.ordinary = Some(result.hits.iter().map(|hit| weigh(counts(hit), &idf)).collect());
        }
        result
    }

    fn rank(&self, query: &str, limit: usize, options: &Options) -> Ranked {
        let (query, extra) = self.count_query(query);
        let vocabulary = self.words.len() + extra.len();
        let word = |term: u32| match self.words.get(term as usize) {
            Some(word) => word.as_str(),
            None => extra[term as usize - self.words.len()].as_str(),
        };
        let scale = |term: u32| options.weights.get(word(term)).copied().unwrap_or(1.0);
        if options.ranking != Ranking::Tfidf {
            let (scored, query_words) = self.search_additive(&query, limit, options, vocabulary, &word);
            return Ranked { scored, query_words, extra };
        }

        let idf = self.idf_with_query(&query, vocabulary);
        let weigh = |counts: &Vector| weigh(counts, &idf);

        let mut query = weigh(&query);
        let query_words = largest(query.iter().map(|&(term, weight)| (term, weight * weight)), QUERY_WORDS, 1.0, &word);
        if !options.weights.is_empty() {
            query.iter_mut().for_each(|(term, weight)| *weight *= scale(*term));
            normalize(&mut query);
        }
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
            if score > 0.0 && options.exclude.is_none_or(|e| document != e + 1) {
                scores.push((document, score));
            }
        }
        // 同じ単語だけを持つ文書の類似度が、丸め誤差でクエリ文書をわずかに超えることがある。
        // クエリ文書(0番)は必ず先頭にする。安定ソートなので、同点は文書番号の小さい順に並ぶ
        scores.sort_by(|a, b| (b.0 == 0).cmp(&(a.0 == 0)).then(b.1.total_cmp(&a.1)));
        scores.truncate(limit);

        let scored = scores.into_iter().map(|(document, similarity)| {
            let raw: Vector = vectors[document]
                .iter()
                .map(|&(term, weight)| {
                    let p = position[term as usize];
                    let query_weight = if p == usize::MAX { 0.0 } else { query[p].1 };
                    (term, query_weight * weight)
                })
                .collect();
            Scored { document: document.checked_sub(1), similarity, total: similarity, raw }
        });
        Ranked { scored: scored.collect(), query_words, extra }
    }

    /// クエリ文書の単語の出現回数と、検索対象にない単語。
    ///
    /// 検索対象にない単語には、この検索の間だけ使うIDを、語彙の続きの番号で振る。
    fn count_query(&self, query: &str) -> (Vector, Vec<String>) {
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
        (query, extra)
    }

    /// クエリ文書も1文書として数えたIDF。
    fn idf_with_query(&self, query: &Vector, vocabulary: usize) -> Vec<f64> {
        let mut frequency = self.frequency.clone();
        frequency.resize(vocabulary, 0);
        for &(term, _) in query {
            frequency[term as usize] += 1;
        }
        let total = ((self.counts.len() + 1) as f64).ln();
        frequency.iter().map(|&f| total - f64::from(f).ln()).collect()
    }

    /// 論文の方法(TF-IDF)で検索し、類似貢献度がどれだけ少数の単語に集まるかを、比較法と並べて求める。
    ///
    /// クエリ文書自身を含めて最大`limit`件の、単語ごとの平均を大きい順に足す。似ている文書がなければ`None`。
    pub fn concentration(&self, query: &str, limit: usize, exclude: Option<usize>, top: usize) -> Option<Concentration> {
        let result = self.search_with(query, limit, &Options { exclude, ..Options::default() });
        if result.hits.len() < 2 {
            return None;
        }
        let (query, extra) = self.count_query(query);
        let idf = self.idf_with_query(&query, result.vocabulary);
        let mut proposed = vec![0.0; result.vocabulary];
        let mut baseline = vec![0.0; result.vocabulary];
        for hit in &result.hits {
            // `contribution`はノルム1なので、合計が1になるように直す
            let sum: f64 = hit.contribution.iter().map(|(_, value)| value).sum();
            for &(term, value) in &hit.contribution {
                proposed[term as usize] += value / sum;
            }
            let counts = hit.document.map_or(&query, |document| &self.counts[document]);
            for (term, weight) in weigh(counts, &idf) {
                baseline[term as usize] += weight * weight;
            }
        }
        let documents = result.hits.len();
        let word = |term: u32| match self.words.get(term as usize) {
            Some(word) => word.as_str(),
            None => extra[term as usize - self.words.len()].as_str(),
        };
        let words = largest((0..).zip(proposed.iter().copied()), top, documents as f64, &word);
        Some(Concentration {
            documents,
            proposed: cumulative(proposed),
            baseline: cumulative(baseline),
            words,
        })
    }

    /// BM25と`HYBRID`の検索。
    ///
    /// 類似度は、クエリ文書の単語ごとの貢献の合計になる。BM25の点数は、同じクエリ文書で取りうる最大値
    /// (すべての単語が無限に多く出る場合)で割って、0から1に収める。順位は割る前と変わらない。
    fn search_additive<'w>(
        &self,
        query: &Vector,
        limit: usize,
        options: &Options,
        vocabulary: usize,
        word: &dyn Fn(u32) -> &'w str,
    ) -> (Vec<Scored>, Vec<(String, f64)>) {
        let n = self.counts.len() as f64;
        let average = (self.lengths.iter().sum::<f64>() / n.max(1.0)).max(1.0);
        // 全文書に出る単語は、文書を区別できないため使わない(TF-IDFと同じ)
        let idf = |term: u32| {
            let f = self.frequency.get(term as usize).map_or(0.0, |&f| f64::from(f));
            if f >= n { 0.0 } else { (1.0 + (n - f + 0.5) / (f + 0.5)).ln() }
        };
        let repeated = |count: f64| count * (K3 + 1.0) / (count + K3);
        let base: Vector = query.iter().map(|&(term, count)| (term, repeated(count) * idf(term))).collect();
        let sum: f64 = base.iter().map(|(_, weight)| weight).sum();
        let query_words = largest(base.iter().copied(), QUERY_WORDS, sum, word);

        let scale = |term: u32| options.weights.get(word(term)).copied().unwrap_or(1.0);
        let weights: Vector = base.iter().map(|&(term, weight)| (term, weight * scale(term))).collect();
        let total: f64 = weights.iter().map(|(_, weight)| weight).sum();
        if total <= 0.0 {
            return (Vec::new(), query_words);
        }
        let semantic = match (options.ranking, &options.semantic) {
            (Ranking::Hybrid, Some(semantic)) => {
                let counts = query.iter().map(|&(term, count)| (word(term), repeated(count) * scale(term)));
                Some((semantic, semantic.query(counts)))
            }
            _ => None,
        };
        let lexical_weight = if semantic.is_some() { 1.0 - SEMANTIC_WEIGHT } else { 1.0 };

        let mut position = vec![usize::MAX; vocabulary];
        for (i, &(term, _)) in weights.iter().enumerate() {
            position[term as usize] = i;
        }
        // `counts`の文書について、BM25の部分の貢献をクエリ文書の単語順に書き込む
        let lexical = |counts: &Vector, length: f64, values: &mut [f64]| {
            values.fill(0.0);
            for &(term, count) in counts {
                let p = position[term as usize];
                if p != usize::MAX {
                    let saturation = count / (count + K1 * (1.0 - B + B * length / average));
                    values[p] = lexical_weight * weights[p].1 / total * saturation;
                }
            }
        };

        let mut values = vec![0.0; weights.len()];
        let mut scores: Vec<(usize, f64)> = Vec::new();
        for (document, counts) in self.counts.iter().enumerate() {
            if options.exclude == Some(document) {
                continue;
            }
            lexical(counts, self.lengths[document], &mut values);
            let mut score: f64 = values.iter().sum();
            if let Some((semantic, query)) = &semantic {
                score += SEMANTIC_WEIGHT * semantic.similarity(query, document);
            }
            if score > 0.0 {
                scores.push((document, score));
            }
        }
        // 安定ソートなので、同点は文書番号の小さい順に並ぶ
        scores.sort_by(|a, b| b.1.total_cmp(&a.1));
        scores.truncate(limit.saturating_sub(1));

        let own = std::iter::once((None, 1.0));
        let scored = own.chain(scores.into_iter().map(|(document, score)| (Some(document), score)));
        let scored = scored.map(|(document, similarity)| {
            match document {
                Some(d) => lexical(&self.counts[d], self.lengths[d], &mut values),
                None => lexical(query, query.iter().map(|(_, count)| count).sum(), &mut values),
            }
            if let Some((semantic, query)) = &semantic {
                for (value, part) in values.iter_mut().zip(semantic.contributions(query, document)) {
                    // 意味が逆を向く単語は類似度を下げるが、似ている理由にはならない
                    *value = (*value + SEMANTIC_WEIGHT * part).max(0.0);
                }
            }
            let raw: Vector = weights.iter().zip(&values).map(|(&(term, _), &value)| (term, value)).collect();
            Scored { document, similarity, total: values.iter().sum(), raw }
        });
        (scored.collect(), query_words)
    }
}

/// 順位が決まった1文書。
struct Scored {
    document: Option<usize>,
    similarity: f64,
    /// 貢献の割合を求めるときの分母
    total: f64,
    /// 単語ごとの、類似度への貢献
    raw: Vector,
}

/// 類似貢献度から、説明語とグラフに使うベクトルを求める。
fn hits<'a>(scored: Vec<Scored>, distinct: bool, word: &dyn Fn(u32) -> &'a str) -> Vec<Hit> {
    let chosen = if distinct { distinct_keywords(&scored, word) } else { vec![None; scored.len()] };
    let mut groups: HashMap<u32, usize> = HashMap::new();
    scored
        .into_iter()
        .zip(chosen)
        .map(|(Scored { document, similarity, total, raw }, chosen)| {
            let keyword = chosen.unwrap_or_else(|| keyword(&raw, word));
            let next = groups.len() + 1;
            let group = *groups.entry(keyword).or_insert(next);
            // 安定ソートなので、論文の選び方では、同点でも先頭は説明語と一致する(記号が最大の場合を除く)
            let mut top_words = largest(raw.iter().copied(), TOP_WORDS, total, word);
            // 上位に入らない単語が説明語になったときは、その割合も分かるように最後の単語と入れ替える
            if !top_words.is_empty() && top_words.iter().all(|(w, _)| w != word(keyword)) {
                let value = raw.iter().find(|&&(term, _)| term == keyword).map_or(0.0, |&(_, value)| value);
                top_words.pop();
                top_words.push((word(keyword).to_owned(), value / total));
            }
            // C版は中間ファイルに有効数字7桁で書き出していた。
            // 同点の判定が変わらないよう、ここでも同じ桁に丸める
            let mut contribution: Vector =
                raw.into_iter().map(|(term, value)| (term, round_significant(value))).collect();
            normalize(&mut contribution);
            Hit { document, keyword: word(keyword).to_owned(), group, similarity, top_words, contribution, topic: None }
        })
        .collect()
}

/// 文字か数字を含む単語かどうか。読点や全角空白のような単語は、似ている理由の説明にならない。
fn is_readable(word: &str) -> bool {
    word.chars().any(char::is_alphanumeric)
}

/// 類似貢献度が最大の単語。記号だけの単語は、ほかに候補がない場合だけ選ぶ。
fn keyword<'a>(raw: &Vector, word: &dyn Fn(u32) -> &'a str) -> u32 {
    let mut best = (0, 0.0);
    let mut symbol = (0, 0.0);
    for &(term, value) in raw {
        let best = if is_readable(word(term)) { &mut best } else { &mut symbol };
        if value > best.1 {
            *best = (term, value);
        }
    }
    if best.1 > 0.0 { best.0 } else { symbol.0 }
}

/// 色を付ける単語を先にまとめて選び、各文書をその中の合う単語に割り当てる(論文にない追加の方法)。
///
/// 検索結果の多くに共通する単語の点数を下げたうえで、各文書の点数の最大値の合計が大きくなる単語を
/// 1つずつ加える。割り当てでは、すでに多くの文書が付いている単語を選びにくくする。
/// `None`は、クエリ文書と、記号しか共通しない文書。論文の方法で説明語を選ぶ。
fn distinct_keywords<'a>(scored: &[Scored], word: &dyn Fn(u32) -> &'a str) -> Vec<Option<u32>> {
    let words = |s: &Scored| -> Vector {
        let words = s.raw.iter().copied().filter(|&(term, value)| value > 0.0 && is_readable(word(term)));
        if s.document.is_some() { words.collect() } else { Vec::new() }
    };
    let contributions: Vec<Vector> = scored.iter().map(words).collect();
    let mut common: HashMap<u32, f64> = HashMap::new();
    for &(term, _) in contributions.iter().flatten() {
        *common.entry(term).or_default() += 1.0;
    }
    let size = scored.len() as f64;
    let largest = |values: &Vector| values.iter().map(|&(_, value)| value).fold(0.0, f64::max);
    // 文書ごとに、最大を1にした点数
    let scores: Vec<Vector> = contributions
        .iter()
        .map(|values| {
            let lower = |&(term, value): &(u32, f64)| (term, value * (size / common[&term]).ln().powf(DISTINCT_POWER));
            let mut scores: Vector = values.iter().map(lower).collect();
            let max = largest(&scores);
            scores.iter_mut().for_each(|(_, score)| *score /= max);
            scores
        })
        .collect();

    // 同点のときに結果が変わらないよう、単語IDの順に調べる
    let mut documents: BTreeMap<u32, Vector> = BTreeMap::new();
    for (i, scores) in scores.iter().enumerate() {
        for &(term, score) in scores {
            documents.entry(term).or_default().push((i as u32, score));
        }
    }
    let mut covered = vec![0.0; scored.len()];
    let mut selected: Vec<u32> = Vec::new();
    while selected.len() < COLORS {
        let mut best = (0, 0.0);
        for (&term, scores) in &documents {
            let gain = scores.iter().map(|&(i, score)| (score - covered[i as usize]).max(0.0)).sum();
            if gain > best.1 {
                best = (term, gain);
            }
        }
        if best.1 <= 0.0 {
            break;
        }
        for &(i, score) in &documents[&best.0] {
            covered[i as usize] = score.max(covered[i as usize]);
        }
        selected.push(best.0);
    }

    let mut load: HashMap<u32, f64> = HashMap::new();
    let mut assigned: Vec<Option<u32>> = vec![None; scored.len()];
    for _ in 0..ASSIGN_ROUNDS {
        let mut changed = false;
        for (scores, assigned) in scores.iter().zip(&mut assigned) {
            if let Some(term) = assigned {
                *load.entry(*term).or_default() -= 1.0;
            }
            let mut best = (None, f64::NEG_INFINITY);
            for &(term, score) in scores.iter().filter(|(term, _)| selected.contains(term)) {
                let score = score - load.get(&term).copied().unwrap_or(0.0) / size;
                if score > best.1 {
                    best = (Some(term), score);
                }
            }
            changed |= *assigned != best.0;
            *assigned = best.0;
            if let Some(term) = assigned {
                *load.entry(*term).or_default() += 1.0;
            }
        }
        if !changed {
            break;
        }
    }
    let is_reason = |values: &Vector, keyword: u32| {
        let value = values.iter().find(|&&(term, _)| term == keyword).map_or(0.0, |&(_, value)| value);
        value >= MIN_SHARE * largest(values)
    };
    // 選んだ単語が合わない文書は、点数が最大の単語にする。論文の方法に戻すと、共通する単語に再び集まる
    let own = |scores: &Vector| scores.iter().find(|(_, score)| *score >= 1.0).map(|&(term, _)| term);
    let documents = assigned.into_iter().zip(contributions.iter().zip(&scores));
    documents.map(|(k, (values, scores))| k.filter(|&k| is_reason(values, k)).or_else(|| own(scores))).collect()
}

/// 値が0より大きい単語を、大きい順に最大`limit`語と、`total`に占める割合で返す。
fn largest<'a>(
    values: impl Iterator<Item = (u32, f64)>,
    limit: usize,
    total: f64,
    word: &dyn Fn(u32) -> &'a str,
) -> Vec<(String, f64)> {
    let mut values: Vec<_> = values.filter(|&(_, value)| value > 0.0).collect();
    values.sort_by(|a, b| b.1.total_cmp(&a.1));
    values.into_iter().take(limit).map(|(term, value)| (word(term).to_owned(), value / total)).collect()
}

/// 出現回数にIDFを掛け、ノルム1に正規化したベクトル。
fn weigh(counts: &Vector, idf: &[f64]) -> Vector {
    let mut vector: Vector = counts.iter().map(|&(term, n)| (term, n * idf[term as usize])).collect();
    normalize(&mut vector);
    vector
}

/// 0より大きい値を大きい順に足し、合計に占める割合の累積にする。
fn cumulative(mut values: Vec<f64>) -> Vec<f64> {
    values.retain(|&value| value > 0.0);
    values.sort_by(|a, b| b.total_cmp(a));
    let total: f64 = values.iter().sum();
    let mut sum = 0.0;
    values
        .into_iter()
        .map(|value| {
            sum += value;
            sum / total
        })
        .collect()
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

    #[test]
    fn 索引から取り出した単語でも同じ検索結果になる() {
        let documents = ["猫 が 鳴く 猫 空", "犬 が 走る", "鳥 が 飛ぶ 空", "犬 と 猫"];
        let index = Index::new(documents);
        assert_eq!(index.text(0), "猫 猫 が 鳴く 空");
        let search = |query: &str| -> Vec<_> {
            index.search(query, 5).hits.into_iter().map(|hit| (hit.document, hit.similarity, hit.keyword)).collect()
        };
        assert_eq!(search(&index.text(0)), search(documents[0]));
    }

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

    fn with(ranking: Ranking, weights: &[(&str, f64)], exclude: Option<usize>) -> Options<'static> {
        let weights = weights.iter().map(|&(word, weight)| (word.to_owned(), weight)).collect();
        Options { ranking, weights, exclude, ..Options::default() }
    }

    #[test]
    fn bm25の類似度は定義どおりの点数を最大値で割った値になる() {
        let result = index().search_with("犬 が 鳴く", 10, &with(Ranking::Bm25, &[], None));
        let documents: Vec<_> = result.hits.iter().map(|h| h.document).collect();
        assert_eq!(documents, [None, Some(3), Some(0)]);
        // 「が」は全文書に出るため使わない。犬は2文書、鳴くは1文書に出る。文書の長さは3、平均は3.25
        let (dog, cry) = ((1.0f64 + 2.5 / 2.5).ln(), (1.0f64 + 3.5 / 1.5).ln());
        let saturation = 1.0 / (1.0 + 1.2 * (0.25 + 0.75 * 3.0 / 3.25));
        assert!((result.hits[1].similarity - saturation).abs() < 1e-12);
        assert!((result.hits[2].similarity - saturation * dog / (dog + cry)).abs() < 1e-12);
        for hit in &result.hits {
            assert_eq!(hit.top_words[0].0, hit.keyword);
            assert!((hit.top_words.iter().map(|(_, share)| share).sum::<f64>() - 1.0).abs() < 1e-12);
        }
        assert_eq!(result.query_words.iter().map(|(w, _)| w.as_str()).collect::<Vec<_>>(), ["鳴く", "犬"]);
        assert!(index().search_with("が", 10, &with(Ranking::Bm25, &[], None)).hits.is_empty());
    }

    #[test]
    fn 重みを変えると順位と説明語が変わり0の単語は使わない() {
        for ranking in [Ranking::Tfidf, Ranking::Bm25] {
            let index = Index::new(["犬 走る", "猫 走る", "車 鳴く", "鳥"]);
            let first = |weights: &[(&str, f64)]| {
                let result = index.search_with("犬 鳴く", 10, &with(ranking, weights, None));
                assert_eq!(result.query_words.len(), 2, "重みを変えても、クエリ文書の単語は残る");
                result.hits.iter().skip(1).map(|h| (h.document.unwrap(), h.keyword.clone())).collect::<Vec<_>>()
            };
            let (dog, cry) = ((0, "犬".to_owned()), (2, "鳴く".to_owned()));
            assert_eq!(first(&[("犬", 3.0)]), [dog.clone(), cry.clone()], "{ranking:?}");
            assert_eq!(first(&[("鳴く", 3.0)]), [cry.clone(), dog], "{ranking:?}");
            assert_eq!(first(&[("犬", 0.0)]), [cry], "{ranking:?}");
            assert!(first(&[("犬", 0.0), ("鳴く", 0.0)]).is_empty(), "{ranking:?}");
        }
    }

    #[test]
    fn 記号だけの単語はほかに候補がなければ説明語にする() {
        // 「，」は1件、「犬」は2件に出るため、「，」の類似貢献度が最大になる
        let index = Index::new(["犬 ，", "犬 走る", "　 猫", "車", "鳥"]);
        for ranking in [Ranking::Tfidf, Ranking::Bm25] {
            let hits = index.search_with("犬 ， 　", 10, &with(ranking, &[], None)).hits;
            let found = |document| hits.iter().find(|h| h.document == Some(document)).unwrap();
            assert_eq!(found(0).top_words[0].0, "，", "似ている理由の割合は変えない");
            assert_eq!(found(0).keyword, "犬");
            assert_eq!(found(2).keyword, "　");
            assert_eq!((hits[0].keyword.as_str(), found(1).group), ("犬", hits[0].group));
        }
    }

    #[test]
    fn 偏りを減らすと多くに共通する単語が説明語になりにくい() {
        // 3件に共通する「旅行」より、1件だけの「京都」の点数が高くなる。線に使うベクトルは変えない
        let index = Index::new(["旅行 旅行 旅行 京都", "旅行 海", "旅行 山", "車", "鳥", "猫", "犬", "空"]);
        let search = |distinct_keywords| {
            index.search_with("旅行 旅行 京都", 10, &Options { distinct_keywords, ..Options::default() }).hits
        };
        let (paper, distinct) = (search(false), search(true));
        let keywords = |hits: &[Hit]| hits.iter().map(|h| h.keyword.clone()).collect::<Vec<_>>();
        assert_eq!(keywords(&paper), ["旅行", "旅行", "旅行", "旅行"]);
        assert_eq!(keywords(&distinct), ["旅行", "京都", "旅行", "旅行"], "クエリ文書は変えない");
        for (a, b) in paper.iter().zip(&distinct) {
            assert_eq!((a.document, a.similarity, &a.top_words), (b.document, b.similarity, &b.top_words));
            assert_eq!(a.contribution, b.contribution);
        }
    }

    #[test]
    fn 偏りを減らすときは文書の多い単語に集まりにくく関係の薄い単語は選ばない() {
        let scored = |document, raw: &[(u32, f64)]| {
            let total = raw.iter().map(|(_, value)| value).sum();
            Scored { document, similarity: total, total, raw: raw.to_vec() }
        };
        let names = ["旅行", "京都", "大阪", "，", "温泉"];
        let word = |term: u32| names[term as usize];
        // 半分は京都、半分は大阪の話で、「旅行」がすべてに共通する。「，」の貢献度は最も大きい
        let mut documents = vec![scored(None, &[(0, 1.0), (1, 1.0), (2, 1.0), (3, 2.0)])];
        documents.extend((0..20).map(|d| scored(Some(d), &[(0, 1.0), (1 + d as u32 % 2, 0.8), (3, 2.0)])));
        // 選んだ単語の貢献度が最大の単語の半分に満たない文書は、その文書で点数が最大の単語にする
        documents.push(scored(Some(20), &[(1, 0.3), (4, 1.0)]));
        let keywords = |distinct| -> Vec<String> {
            let copy = documents.iter().map(|s| scored(s.document, &s.raw)).collect();
            hits(copy, distinct, &word).into_iter().map(|hit| hit.keyword).collect()
        };
        assert!(keywords(false)[..21].iter().all(|k| k == "旅行"));
        let distinct = keywords(true);
        assert_eq!((distinct[0].as_str(), distinct[21].as_str()), ("旅行", "温泉"));
        assert_eq!(distinct[1..21].iter().filter(|k| *k == "京都").count(), 10);
        assert_eq!(distinct[1..21].iter().filter(|k| *k == "大阪").count(), 10);
        assert_eq!(distinct, keywords(true), "何度計算しても同じ結果になる");
    }

    #[test]
    fn 混ぜた類似度は類似貢献度と通常の類似度の平均になる() {
        let index = Index::new(["犬 公園 散歩", "犬 海 散歩", "猫 公園 魚", "車", "鳥 空"]);
        for ranking in [Ranking::Tfidf, Ranking::Bm25] {
            let options = Options { ranking, blend_similarity: true, ..Options::default() };
            let result = index.search_with("犬 公園", 10, &options);
            let paper = index.search_with("犬 公園", 10, &with(ranking, &[], None));
            assert_eq!(paper.links().1, paper.vocabulary);
            let (links, vocabulary) = result.links();
            assert!(links.iter().flatten().all(|&(term, _)| (term as usize) < vocabulary));
            let ordinary = result.ordinary.as_ref().unwrap();
            for i in 0..links.len() {
                assert_eq!(paper.links().0[i], result.hits[i].contribution);
                assert!((cosine(&links[i], &links[i]) - 1.0).abs() < 1e-9);
                for j in 0..i {
                    let contribution = cosine(&result.hits[i].contribution, &result.hits[j].contribution);
                    let mean = (contribution + cosine(&ordinary[i], &ordinary[j])) / 2.0;
                    assert!((cosine(&links[i], &links[j]) - mean).abs() < 1e-12);
                }
            }
            // 除いた単語は、文書同士の比較にも使わない
            let excluded = Options { blend_similarity: true, ..with(ranking, &[("犬", 0.0)], None) };
            let dog = index.ids["犬"];
            let ordinary = index.search_with("犬 公園", 10, &excluded).ordinary.unwrap();
            assert!(ordinary.iter().flatten().all(|&(term, value)| term != dog || value == 0.0));
        }
    }

    #[test]
    fn 上位に入らない単語が説明語になったときも割合を返す() {
        let raw = |values: &[f64]| (0..).zip(values.iter().copied()).collect::<Vector>();
        let scored = |document, raw: Vector| {
            let total = raw.iter().map(|(_, value)| value).sum();
            Scored { document, similarity: total, total, raw }
        };
        // 0〜4番の単語はすべての文書に共通し、5番の単語は1件だけにある
        let mut documents = vec![scored(None, raw(&[1.0; 6])), scored(Some(0), raw(&[0.2, 0.19, 0.18, 0.17, 0.16, 0.1]))];
        documents.extend((1..30).map(|d| scored(Some(d), raw(&[0.2, 0.2, 0.2, 0.2, 0.2]))));
        let names = ["一", "二", "三", "四", "五", "六"];
        let hits = hits(documents, true, &|term| names[term as usize]);
        assert_eq!((hits[1].keyword.as_str(), hits[1].top_words.len()), ("六", TOP_WORDS));
        assert_eq!(hits[1].top_words.last().unwrap().0, "六");
        assert!((hits[1].top_words.last().unwrap().1 - 0.1).abs() < 1e-12);
        assert!(hits[1].top_words.is_sorted_by(|a, b| a.1 >= b.1));
    }

    #[test]
    fn 指定した文書を結果から除く() {
        for ranking in [Ranking::Tfidf, Ranking::Bm25] {
            let result = index().search_with("犬 が 鳴く", 10, &with(ranking, &[], Some(3)));
            let documents: Vec<_> = result.hits.iter().map(|h| h.document).collect();
            assert_eq!(documents, [None, Some(0)], "{ranking:?}");
        }
    }

    fn topics(words: &[&str]) -> Vec<Topic> {
        words.iter().map(|words| Topic { text: words.replace(' ', ""), words: (*words).to_owned() }).collect()
    }

    #[test]
    fn 話題ごとの結果を交互に並べて重なる文書は先の話題だけに残す() {
        let index = Index::new(["犬 走る", "犬 犬 走る", "猫 眠る", "猫 眠る 犬", "鳥 飛ぶ"]);
        for ranking in [Ranking::Tfidf, Ranking::Bm25] {
            let options = with(ranking, &[], None);
            let parts = topics(&["犬 走る 未知", "猫 眠る 謎"]);
            let result = index.search_topics("犬 走る 未知 猫 眠る 謎", parts.clone(), 10, &options);
            let found: Vec<_> = result.hits.iter().map(|h| (h.document, h.topic)).collect();
            assert_eq!(found[0], (None, None), "{ranking:?}");
            assert_eq!(found[1..3], [(Some(0), Some(0)), (Some(2), Some(1))], "{ranking:?}");
            assert_eq!(found[3..], [(Some(1), Some(0)), (Some(3), Some(1))], "{ranking:?}");
            // 類似度は、その話題だけで検索したときの値になる
            let own = index.search_with("猫 眠る 謎", 10, &options);
            assert_eq!(result.hits[2].similarity, own.hits[1].similarity);
            // 検索対象にない単語のIDだけは、検索ごとに変わる
            let shared = |hit: &Hit| hit.contribution.iter().copied().filter(|(_, v)| *v > 0.0).collect::<Vector>();
            assert_eq!(shared(&result.hits[2]), shared(&own.hits[1]));
            assert_eq!(result.topics.iter().map(|(topic, _)| topic.clone()).collect::<Vec<_>>(), parts);
            assert!(result.hits.iter().flat_map(|h| &h.contribution).all(|&(term, _)| (term as usize) < result.vocabulary));
            assert_eq!(index.search_topics("犬 走る 猫 眠る", parts, 3, &options).hits.len(), 3);
        }
    }

    #[test]
    fn 話題が1つなら普通の検索と同じ結果になる() {
        let (index, options) = (index(), Options { blend_similarity: true, ..Options::default() });
        let plain = index.search_with("犬 が 鳴く", 10, &options);
        for parts in [topics(&["犬 が 鳴く"]), Vec::new()] {
            let result = index.search_topics("犬 が 鳴く", parts, 10, &options);
            assert_eq!(result.links(), plain.links());
            for (a, b) in result.hits.iter().zip(&plain.hits) {
                assert_eq!((a.document, a.similarity, &a.keyword), (b.document, b.similarity, &b.keyword));
                assert_eq!(a.topic, a.document.map(|_| 0));
            }
        }
    }

    #[test]
    fn 貢献度の集まり方は定義どおりの累積になる() {
        // 「犬」と「鳴く」のクエリ。IDFは、クエリを含む5文書のうち、犬と鳴くが2文書、走るが3文書に出る場合の値
        let index = Index::new(["犬 走る", "猫 走る", "車 走る", "鳴く"]);
        let result = index.concentration("犬 鳴く", 10, None, 10).unwrap();
        // 似ている文書は、クエリ自身、「鳴く」、「犬 走る」の3件
        assert_eq!(result.documents, 3);
        let idf = |f: f64| (5.0f64 / f).ln();
        let (dog, cry, run) = (idf(2.0), idf(2.0), idf(3.0));
        // 類似貢献度: クエリ自身は犬と鳴くが半分ずつ、「鳴く」は鳴くだけ、「犬 走る」は犬だけ
        let own = dog * dog / (dog * dog + cry * cry);
        let expected = [(own + 1.0) / 3.0, 1.0];
        for (value, expected) in result.proposed.iter().zip(expected) {
            assert!((value - expected).abs() < 1e-6, "{:?}", result.proposed);
        }
        assert_eq!(result.proposed.len(), 2);
        // 比較法: 「犬 走る」の走るにも、クエリに関係なく割合が付く
        let running = run * run / (dog * dog + run * run) / 3.0;
        assert_eq!(result.baseline.len(), 3);
        assert!((result.baseline[1] - (1.0 - running)).abs() < 1e-12, "{:?}", result.baseline);
        assert!((result.baseline[2] - 1.0).abs() < 1e-12);
        assert!((result.words.iter().map(|(_, share)| share).sum::<f64>() - 1.0).abs() < 1e-6);
        assert!(index.concentration("飛行機", 10, None, 10).is_none());
        assert_eq!(index.concentration("犬 鳴く", 10, Some(0), 10).unwrap().documents, 2);
    }

    #[test]
    fn コサイン類似度は単語の並び順に依存しない() {
        let a = vec![(2, 0.6), (0, 0.8)];
        let b = vec![(0, 0.8), (2, 0.6)];
        assert!((cosine(&a, &b) - 1.0).abs() < 1e-12);
    }
}
