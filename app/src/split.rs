//! 検索結果にもとづく話題分割(論文にない追加の方法)。
//!
//! 文を1つずつ検索し、同じ文書が見つかる文が続く範囲を1つの話題とみなす。文`s`の検索結果を
//! ノルム1のベクトル`u_s`で表し、`Σ‖まとまりの中のu_sの和‖ − 罰則 × まとまりの数`が最大になる区切りを、
//! 動的計画法で求める。話題を分けるかどうかも、この計算で決まる。
//!
//! 罰則の大きさは、検索対象だけから決める。無作為に選んだ文書を1〜3件つなぎ、元の文書の境目を
//! 最もよく当てる値を使う。人が付けた正解や分類は使わない。合う罰則は文章の長さによって変わるため、
//! つなぐ文書は、分けたい文章と同じくらいの長さに切っておく。

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};

use crate::dataset::Dataset;
use crate::rng::Rng;
use crate::search::{Index, Vector};
use crate::tokenizer::Tokenizer;

/// 1つの文に使う、検索結果の件数
const RESULTS: usize = 1000;
/// これより単語の少ない文は、次の文とつなげる
const MIN_WORDS: usize = 10;
/// 文の数の上限。超える文章では、つなげる単語の数を増やして収める
const MAX_UNITS: usize = 200;
/// 罰則を決めるときに、1つの文書から使う文の数の上限
const MAX_CALIBRATION_UNITS: usize = 60;
/// 罰則を決める文章の長さ(文の数)。分けたい文章の長さ以上で、最も小さいものを使う
const LENGTHS: [usize; 9] = [6, 9, 12, 18, 24, 36, 48, 60, 180];
/// 罰則を決めるときに試す、つなぐ文書の数ごとの組の数
const CALIBRATION_SETS: usize = 150;
/// 罰則の候補
const PENALTY_STEP: f64 = 0.05;
const PENALTIES: std::ops::RangeInclusive<usize> = 6..=200;
/// 文書が少なく、罰則を決められないときの値
const DEFAULT_PENALTY: f64 = 0.9;

/// 1つの話題。
#[derive(Clone, Debug, PartialEq)]
pub struct Topic {
    /// 元の文章の、この話題の範囲。話題の順につなげると、元の文章に戻る
    pub text: String,
    /// `text`の単語を空白で区切ったもの
    pub words: String,
}

/// 分割の1単位(文か、短い文をつなげたもの)。
pub(crate) struct Unit {
    pub text: String,
    pub words: Vec<String>,
}

/// 検索対象ごとに1度だけ作る、分割の準備。
pub struct Splitter {
    idf: Vec<f64>,
    /// 単語ごとの、その単語を持つ文書と重み
    postings: Vec<Vec<(u32, f32)>>,
    documents: usize,
    /// 文章の長さごとの罰則。最初に使うときに計算する
    penalties: Mutex<HashMap<usize, f64>>,
}

impl Splitter {
    pub fn new(index: &Index) -> Self {
        let documents = index.len();
        let mut postings = vec![Vec::new(); index.vocabulary()];
        for (document, vector) in index.document_vectors().iter().enumerate() {
            for &(term, weight) in vector {
                postings[term as usize].push((document as u32, weight as f32));
            }
        }
        // 全文書に出る単語は重みが0のため、`postings`では空になる
        let idf = postings.iter().map(|p| if p.is_empty() { 0.0 } else { (documents as f64 / p.len() as f64).ln() });
        Self { idf: idf.collect(), postings, documents, penalties: Mutex::default() }
    }

    /// 文が`length`個の文章に合う罰則。計算には、最大で1秒ほどかかる。
    fn penalty(&self, dataset: &Dataset, tokenizer: &Tokenizer, length: usize) -> Result<f64, String> {
        let length = LENGTHS.into_iter().find(|&l| l >= length).unwrap_or(LENGTHS[LENGTHS.len() - 1]);
        // 同じ計算を同時に始めないように、終わるまで持っておく
        let mut penalties = self.penalties.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(&penalty) = penalties.get(&length) {
            return Ok(penalty);
        }
        let penalty = self.calibrate(dataset, tokenizer, length)?;
        penalties.insert(length, penalty);
        Ok(penalty)
    }

    /// 文章を話題に分ける。`exclude`は、検索結果に使わない文書(0始まり)。
    pub fn split(
        &self,
        dataset: &Dataset,
        tokenizer: &Tokenizer,
        text: &str,
        exclude: Option<usize>,
    ) -> Result<Vec<Topic>, String> {
        let units = units(text, tokenizer, MAX_UNITS)?;
        let blocks = self.assign(dataset, tokenizer, &units, exclude.as_slice())?;
        let mut topics: Vec<Topic> = Vec::new();
        for (i, (unit, block)) in units.iter().zip(&blocks).enumerate() {
            if i == 0 || *block != blocks[i - 1] {
                topics.push(Topic { text: String::new(), words: String::new() });
            }
            let topic = topics.last_mut().expect("直前に加えた");
            topic.text.push_str(&unit.text);
            for word in &unit.words {
                if !topic.words.is_empty() {
                    topic.words.push(' ');
                }
                topic.words.push_str(word);
            }
        }
        Ok(topics)
    }

    /// 文ごとの話題の番号。0から始まり、続いた文だけが同じ番号になる。
    pub(crate) fn assign(
        &self,
        dataset: &Dataset,
        tokenizer: &Tokenizer,
        units: &[Unit],
        exclude: &[usize],
    ) -> Result<Vec<usize>, String> {
        let penalty = if units.len() > 1 { self.penalty(dataset, tokenizer, units.len())? } else { 0.0 };
        Ok(partition(&self.similarities(&dataset.index, units, exclude), penalty))
    }

    /// 単語の出現回数で表した文章と、すべての文書の類似度。順位はコサイン類似度と同じ。
    pub(crate) fn scores(&self, counts: &HashMap<u32, f64>, exclude: &[usize]) -> Vec<f64> {
        let mut query: Vector = counts.iter().map(|(&term, n)| (term, n * self.idf[term as usize])).collect();
        // 足す順番を決めて、同じ文章からいつも同じ結果を得る
        query.sort_unstable_by_key(|&(term, _)| term);
        let mut scores = vec![0.0; self.documents];
        for (term, weight) in query {
            for &(document, value) in &self.postings[term as usize] {
                scores[document as usize] += weight * f64::from(value);
            }
        }
        for &document in exclude.iter().filter(|&&document| document < self.documents) {
            scores[document] = 0.0;
        }
        scores
    }

    /// 文の検索結果。上位の文書とコサイン類似度を、ノルム1にしたもの。
    fn results(&self, index: &Index, words: &[String], exclude: &[usize]) -> Vector {
        let mut counts: HashMap<u32, f64> = HashMap::new();
        for term in words.iter().filter_map(|word| index.term(word)) {
            *counts.entry(term).or_default() += 1.0;
        }
        let scores = self.scores(&counts, exclude);
        let mut best: Vector = (0..).zip(scores).filter(|&(_, score)| score > 0.0).collect();
        if best.len() > RESULTS {
            best.select_nth_unstable_by(RESULTS - 1, |a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
            best.truncate(RESULTS);
        }
        let norm = best.iter().map(|(_, score)| score * score).sum::<f64>().sqrt();
        best.iter_mut().for_each(|(_, score)| *score /= norm);
        best
    }

    /// すべての文の組の、検索結果のコサイン類似度。
    fn similarities(&self, index: &Index, units: &[Unit], exclude: &[usize]) -> Vec<Vec<f64>> {
        let results: Vec<Vector> = units.iter().map(|unit| self.results(index, &unit.words, exclude)).collect();
        let mut similarities = vec![vec![0.0; units.len()]; units.len()];
        let mut dense = vec![0.0; self.documents];
        for (i, result) in results.iter().enumerate() {
            for &(document, value) in result {
                dense[document as usize] = value;
            }
            for (k, other) in results.iter().enumerate().skip(i) {
                let similarity = other.iter().map(|&(document, value)| dense[document as usize] * value).sum();
                similarities[i][k] = similarity;
                similarities[k][i] = similarity;
            }
            for &(document, _) in result {
                dense[document as usize] = 0.0;
            }
        }
        similarities
    }

    /// 文書を1〜3件つないだ、文が`length`個以下の文章で、元の文書の境目を最もよく当てる罰則。
    fn calibrate(&self, dataset: &Dataset, tokenizer: &Tokenizer, length: usize) -> Result<f64, String> {
        let pool = shuffled(dataset.texts.len(), 1);
        if pool.len() < 3 {
            return Ok(DEFAULT_PENALTY);
        }
        // 文書が足りるうちは、同じ文書を2度使わない
        let mut drawn = pool.iter().copied().cycle();
        let sets: Vec<Vec<usize>> =
            (1..=3).flat_map(|k| vec![k; CALIBRATION_SETS]).map(|k| drawn.by_ref().take(k).collect()).collect();
        let penalties: Vec<f64> = PENALTIES.map(|i| i as f64 * PENALTY_STEP).collect();
        let measure = |set: &Vec<usize>| -> Result<Vec<f64>, String> {
            let mut all = Vec::new();
            let mut owners = Vec::new();
            for (owner, &document) in set.iter().enumerate() {
                let count = length.div_ceil(set.len()).min(MAX_CALIBRATION_UNITS);
                let units = leading_units(&dataset.texts[document], tokenizer, count)?;
                owners.resize(owners.len() + units.len(), owner);
                all.extend(units);
            }
            let similarities = self.similarities(&dataset.index, &all, set);
            Ok(penalties.iter().map(|&penalty| agreement(&partition(&similarities, penalty), &owners)).collect())
        };

        let next = AtomicUsize::new(0);
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get()).min(sets.len());
        let scores = std::thread::scope(|scope| {
            let work = || {
                let mut done = Vec::new();
                while let Some(set) = sets.get(next.fetch_add(1, Ordering::Relaxed)) {
                    done.push(measure(set)?);
                }
                Ok::<_, String>(done)
            };
            let workers: Vec<_> = (0..threads).map(|_| scope.spawn(work)).collect();
            let mut scores: Vec<Vec<f64>> = Vec::new();
            for worker in workers {
                scores.extend(worker.join().map_err(|_| "話題の分け方の調整が異常終了しました")??);
            }
            Ok::<_, String>(scores)
        })?;
        let mut best = (DEFAULT_PENALTY, f64::NEG_INFINITY);
        for (i, &penalty) in penalties.iter().enumerate() {
            let mut values: Vec<f64> = scores.iter().map(|score| score[i]).collect();
            // スレッドが終わる順番で、足した結果が変わらないようにする
            values.sort_by(f64::total_cmp);
            let total: f64 = values.iter().sum();
            if total > best.1 + 1e-9 {
                best = (penalty, total);
            }
        }
        Ok(best.0)
    }
}

/// 0から`count - 1`までを、種で決まる順に並べ替えたもの。
pub(crate) fn shuffled(count: usize, seed: u32) -> Vec<usize> {
    let mut rng = Rng::new(seed);
    let mut order: Vec<usize> = (0..count).collect();
    for i in (1..count).rev() {
        let random = (u64::from(rng.next()) << 15 | u64::from(rng.next())) as usize;
        order.swap(i, random % (i + 1));
    }
    order
}

/// 文の終わりで区切る。つなげると元の文章に戻る。
fn sentences(text: &str) -> Vec<&str> {
    let mut sentences = Vec::new();
    let mut start = 0;
    let mut characters = text.char_indices().peekable();
    while let Some((i, c)) = characters.next() {
        let is_end = matches!(c, '。' | '．' | '！' | '？' | '!' | '?' | '\n')
            || (c == '.' && characters.peek().is_none_or(|(_, next)| next.is_whitespace()));
        if is_end {
            let end = i + c.len_utf8();
            sentences.push(&text[start..end]);
            start = end;
        }
    }
    if start < text.len() {
        sentences.push(&text[start..]);
    }
    sentences
}

fn tokenize<'a>(sentence: &'a str, tokenizer: &Tokenizer) -> Result<(&'a str, Vec<String>), String> {
    Ok((sentence, tokenizer.wakachi(sentence)?.split_ascii_whitespace().map(str::to_owned).collect()))
}

/// 文章の先頭から最大`count`個の文。長い文書でも、使う部分だけを単語に分ける。
pub(crate) fn leading_units(text: &str, tokenizer: &Tokenizer, count: usize) -> Result<Vec<Unit>, String> {
    let mut used = Vec::new();
    let (mut units, mut words) = (0, 0);
    for sentence in sentences(text) {
        let sentence = tokenize(sentence, tokenizer)?;
        words += sentence.1.len();
        used.push(sentence);
        if words >= MIN_WORDS {
            (units, words) = (units + 1, 0);
        }
        if units == count {
            break;
        }
    }
    Ok(merge(&used, MIN_WORDS))
}

/// 文章を、`MIN_WORDS`語以上の文に分ける。`limit`個を超えるときは、つなげる単語の数を増やす。
fn units(text: &str, tokenizer: &Tokenizer, limit: usize) -> Result<Vec<Unit>, String> {
    let sentences = sentences(text).into_iter().map(|s| tokenize(s, tokenizer)).collect::<Result<Vec<_>, _>>()?;
    let mut minimum = MIN_WORDS;
    loop {
        let units = merge(&sentences, minimum);
        if units.len() <= limit {
            return Ok(units);
        }
        minimum *= 2;
    }
}

fn merge(sentences: &[(&str, Vec<String>)], minimum: usize) -> Vec<Unit> {
    let mut units: Vec<Unit> = Vec::new();
    let mut current = Unit { text: String::new(), words: Vec::new() };
    for (text, words) in sentences {
        current.text.push_str(text);
        current.words.extend_from_slice(words);
        if current.words.len() >= minimum {
            units.push(std::mem::replace(&mut current, Unit { text: String::new(), words: Vec::new() }));
        }
    }
    if !current.text.is_empty() {
        match units.last_mut() {
            // 最後に残った短い文は、直前の文に加える
            Some(last) => {
                last.text.push_str(&current.text);
                last.words.append(&mut current.words);
            }
            None => units.push(current),
        }
    }
    units
}

/// 続いた文をまとまりに分け、文ごとの番号を返す。
fn partition(similarities: &[Vec<f64>], penalty: f64) -> Vec<usize> {
    let n = similarities.len();
    let mut best = vec![f64::NEG_INFINITY; n + 1];
    let mut start = vec![0; n + 1];
    best[0] = 0.0;
    // `squared[a]`は、文`a`から文`b`までのベクトルの和の、ノルムの2乗
    let mut squared = vec![0.0; n];
    for b in 0..n {
        let mut column = 0.0;
        for a in (0..=b).rev() {
            if a < b {
                column += similarities[a][b];
            }
            squared[a] += 2.0 * column + similarities[b][b];
        }
        for a in 0..=b {
            let value = best[a] + squared[a].max(0.0).sqrt() - penalty;
            if value > best[b + 1] + 1e-12 {
                best[b + 1] = value;
                start[b + 1] = a;
            }
        }
    }
    let mut starts = Vec::new();
    let mut end = n;
    while end > 0 {
        starts.push(start[end]);
        end = start[end];
    }
    starts.reverse();
    (0..n).map(|i| starts.partition_point(|&start| start <= i) - 1).collect()
}

/// 2つの文が同じまとまりに入るかどうかの判定が、`owners`と一致する組の割合。
pub(crate) fn agreement(blocks: &[usize], owners: &[usize]) -> f64 {
    let n = blocks.len();
    if n < 2 {
        return 1.0;
    }
    let pairs = (0..n).flat_map(|i| (i + 1..n).map(move |k| (i, k)));
    let same = pairs.filter(|&(i, k)| (blocks[i] == blocks[k]) == (owners[i] == owners[k])).count();
    same as f64 / (n * (n - 1) / 2) as f64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 文の終わりで区切りつなげると元に戻る() {
        let text = "今日は3.5度だ。寒い！\nIt costs 3.5 dollars. Is it? はい";
        let result = sentences(text);
        assert_eq!(result, ["今日は3.5度だ。", "寒い！", "\n", "It costs 3.5 dollars.", " Is it?", " はい"]);
        assert_eq!(result.concat(), text);
        assert!(sentences("").is_empty());
    }

    #[test]
    fn 短い文はつなげて上限の数に収める() {
        let tokenizer = Tokenizer::new().unwrap();
        let text = "one two three. ".repeat(100);
        let all = units(&text, &tokenizer, usize::MAX).unwrap();
        assert_eq!(all.len(), 25);
        assert!(all.iter().all(|unit| unit.words.len() >= MIN_WORDS));
        let few = units(&text, &tokenizer, 10).unwrap();
        assert!(few.len() <= 10);
        for result in [all, few] {
            assert_eq!(result.iter().map(|unit| unit.text.as_str()).collect::<String>(), text);
        }
        let leading = leading_units(&text, &tokenizer, 3).unwrap();
        assert_eq!(leading.iter().map(|unit| unit.text.as_str()).collect::<String>(), text[..12 * 15 - 1]);
        assert_eq!(units("短い。", &tokenizer, 10).unwrap().len(), 1);
        assert!(units("", &tokenizer, 10).unwrap().is_empty());
    }

    /// 動的計画法の結果を、すべての区切り方を調べた結果と比べる。
    #[test]
    fn 区切りは全通りを調べた最大値と一致する() {
        let mut rng = Rng::new(7);
        for _ in 0..20 {
            let vectors: Vec<Vec<f64>> =
                (0..8).map(|_| (0..4).map(|_| f64::from(rng.next()) / 32768.0).collect()).collect();
            let dot = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(x, y)| x * y).sum::<f64>();
            let vectors: Vec<Vec<f64>> =
                vectors.iter().map(|v| v.iter().map(|x| x / dot(v, v).sqrt()).collect()).collect();
            let similarities: Vec<Vec<f64>> =
                vectors.iter().map(|a| vectors.iter().map(|b| dot(a, b)).collect()).collect();
            let value = |blocks: &[usize]| {
                let count = blocks[blocks.len() - 1] + 1;
                let norm = |c: usize| {
                    let members = vectors.iter().zip(blocks).filter(|(_, &b)| b == c);
                    let sum = members.fold(vec![0.0; 4], |s, (v, _)| s.iter().zip(v).map(|(x, y)| x + y).collect());
                    dot(&sum, &sum).sqrt()
                };
                (0..count).map(norm).sum::<f64>() - 0.4 * count as f64
            };
            let best = (0..1u32 << 7)
                .map(|cuts| {
                    let blocks: Vec<usize> =
                        (0..8).map(|i| (cuts & ((1 << i) - 1)).count_ones() as usize).collect();
                    value(&blocks)
                })
                .fold(f64::NEG_INFINITY, f64::max);
            assert!((value(&partition(&similarities, 0.4)) - best).abs() < 1e-9);
        }
    }

    #[test]
    fn 罰則が大きいほどまとまりが少なくなる() {
        // 前半の2つと後半の2つだけが似ている
        let same = |i: usize, k: usize| if i / 2 == k / 2 { 1.0 } else { 0.0 };
        let similarities: Vec<Vec<f64>> = (0..4).map(|i| (0..4).map(|k| same(i, k)).collect()).collect();
        assert_eq!(partition(&similarities, 0.5), [0, 0, 1, 1]);
        assert_eq!(partition(&similarities, 2.0), [0, 0, 0, 0]);
        assert!(partition(&[], 0.5).is_empty());
    }

    #[test]
    fn 話題の違う文章を分け似た文章は分けない() {
        let tokenizer = Tokenizer::new().unwrap();
        let animals = ["犬", "猫", "馬", "牛", "鳥", "羊"];
        let foods = ["苺", "桃", "梨", "栗", "柿", "瓜"];
        // どの文も10語以上で、同じ種類の単語だけが共通する
        let story = |names: &[&str], end: &str, shift: usize| -> String {
            let word = |i: usize| names[(i + shift) % names.len()];
            (0..4).map(|i| format!("{}と{}と{}と{}と{}が{end}。", word(i), word(i + 1), word(i + 2), word(i + 3), word(i + 4))).collect()
        };
        let texts: Vec<String> =
            (0..12).map(|i| if i % 2 == 0 { story(&animals, "野原を走る", i) } else { story(&foods, "台所で煮える", i) }).collect();
        let words = tokenizer.wakachi_all(&texts).unwrap();
        let dataset = Dataset {
            names: texts.clone(),
            index: Index::new(words.iter().map(String::as_str)),
            texts,
            categories: None,
            generated: true,
            report: Default::default(),
        };
        let splitter = Splitter::new(&dataset.index);
        let split = |text: &str, exclude| splitter.split(&dataset, &tokenizer, text, exclude).unwrap();
        let (first, second) = (story(&animals, "野原を走る", 1), story(&foods, "台所で煮える", 2));
        let topics = split(&format!("{first}{second}"), Some(0));
        assert_eq!(topics.iter().map(|topic| topic.text.as_str()).collect::<Vec<_>>(), [&first, &second]);
        assert_eq!(topics[1].words, tokenizer.wakachi_all(&second.split_inclusive('。').map(str::to_owned).collect::<Vec<_>>()).unwrap().join(" "));
        assert_eq!(split(&first, None).len(), 1);
        assert_eq!(split("短い。", None).len(), 1);
        assert!(split("", None).is_empty());
        // 検索対象にない単語だけでも、エラーにならない
        assert_eq!(split(&"未知の語と謎の語と別の語と他の語。".repeat(3), None).iter().map(|t| t.text.len()).sum::<usize>(), 17 * 3 * 3);
    }

    #[test]
    fn 並べ替えはすべての番号を1度ずつ含む() {
        let mut order = shuffled(1000, 1);
        assert_eq!(order, shuffled(1000, 1));
        assert_ne!(order, shuffled(1000, 2));
        assert!(!order.is_sorted());
        order.sort_unstable();
        assert!(order.into_iter().eq(0..1000));
        assert!(shuffled(0, 1).is_empty());
    }

    #[test]
    fn 一致率は同じ組の判定が合う割合になる() {
        assert_eq!(agreement(&[0, 0, 1], &[0, 0, 1]), 1.0);
        assert_eq!(agreement(&[0, 0, 0], &[0, 0, 1]), 1.0 / 3.0);
        assert_eq!(agreement(&[0], &[0]), 1.0);
    }
}
