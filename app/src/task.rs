//! 「人による比較」タブの問題作り(論文にない追加の機能)。
//!
//! 同じ検索結果を、一覧、色分けした一覧、図の3つの画面で見せるための材料と、正解を返す。
//! 同じ種なら同じ問題になるため、参加者が違っても、同じ問題で画面を比べられる。

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::collection::Collection;
use crate::graph::{self, GraphType};
use crate::layout::{self, Fit, LayoutType, Style};
use crate::search::SearchResult;
use crate::server::{App, Conditions, Contribution};
use crate::split;
use crate::trial::categories;

/// 図に入れる文書の数の範囲。クエリ文書も数える
const NODES: std::ops::RangeInclusive<usize> = 30..=200;
/// 1度に作る問題の数と、飛ばす問題の数の上限
const MAX_COUNT: usize = 30;
const MAX_OFFSET: usize = 100;
/// 条件に合う問題を探すときに、調べる文書の数の上限
const MAX_TRIED: usize = 1500;
/// 「似た文書」に出す件数
const SIMILAR: usize = 10;
/// 色を付ける説明語の数。画面の色の数と同じ
const COLORS: usize = 7;
/// 選択肢の数
const CHOICES: usize = 4;
/// 見本と同じ分類の文書の、件数の下限と、割合の上限
const MIN_SAME: usize = 5;
const MAX_SAME: f64 = 0.4;
/// 最も多い説明語の、2番目に多い説明語に対する倍率の下限と、文書全体に占める割合の上限
const MIN_LEAD: f64 = 1.3;
const MAX_LARGEST: f64 = 0.5;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    /// 見本の文書と同じ話題の文書を選ぶ。正解は、データの分類が同じ文書
    Topic,
    /// 入力した文章と似ている理由として、最も多い単語を選ぶ。正解は、件数が最も多い説明語
    Reason,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Request {
    #[serde(default)]
    pub collection: Option<String>,
    kind: Kind,
    seed: u32,
    /// 最初から数えて、使わずに飛ばす問題の数
    #[serde(default)]
    offset: usize,
    count: usize,
    /// 図に入れる文書の数。クエリ文書も数える
    documents: usize,
}

#[derive(Serialize)]
pub struct Reply {
    questions: Vec<Question>,
}

/// 1つの問題。文書の番号は、クエリ文書を0とする、検索結果の順位。
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Question {
    nodes: Vec<Item>,
    /// 線で結ぶ文書の組
    edges: Vec<[usize; 2]>,
    /// 色を付ける説明語。件数の順に並べると答えが分かるため、文字の順に並べる
    legend: Vec<String>,
    /// 見本の文書。`topic`だけで使う
    sample: Option<usize>,
    /// 選択肢の単語。`reason`だけで使う
    choices: Vec<String>,
    /// 正解の文書(`topic`)か、正解の選択肢の番号(`reason`)
    answers: Vec<usize>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Item {
    /// データ内の順番(1始まり)
    document: usize,
    text: String,
    keyword: String,
    contributions: Vec<Contribution>,
    /// 線を結ぶのと同じ類似度で、最も似ている文書。クエリ文書は含めない
    similar: Vec<usize>,
    x: f64,
    y: f64,
    r: u32,
}

struct Answer {
    sample: Option<usize>,
    choices: Vec<String>,
    answers: Vec<usize>,
}

pub fn run(app: &App, collection: &Collection, request: &Request) -> Result<Reply, String> {
    if !(1..=MAX_COUNT).contains(&request.count) || request.offset > MAX_OFFSET {
        return Err(format!("countは1から{MAX_COUNT}まで、offsetは{MAX_OFFSET}までにしてください。"));
    }
    if !NODES.contains(&request.documents) {
        return Err(format!("documentsは{}から{}までにしてください: {}", NODES.start(), NODES.end(), request.documents));
    }
    let dataset = &collection.dataset;
    let categories = categories(dataset);
    if request.kind == Kind::Topic && categories.iter().all(Option::is_none) {
        return Err("このデータには分類がないため、同じ話題の文書を選ぶ問題を作れません。".to_owned());
    }
    let mut order = split::shuffled(dataset.index.len(), request.seed);
    // 2種類の問題で、同じ文章を使わないようにする
    if request.kind == Kind::Reason {
        order.reverse();
    }
    let mut questions = Vec::new();
    let mut skipped = 0;
    for &document in order.iter().take(MAX_TRIED) {
        let conditions = Conditions { exclude: Some(document), blend_similarity: true, ..Conditions::default() };
        let result = app.search(collection, &dataset.index.text(document), request.documents, conditions)?;
        if result.hits.len() < *NODES.start() {
            continue;
        }
        let seed = request.seed.wrapping_add(document as u32);
        let answer = match request.kind {
            Kind::Topic => topic(&result, &categories, seed),
            Kind::Reason => reason(&result, seed),
        };
        let Some(answer) = answer else { continue };
        if skipped < request.offset {
            skipped += 1;
            continue;
        }
        questions.push(question(app, collection, document, &result, answer));
        if questions.len() == request.count {
            return Ok(Reply { questions });
        }
    }
    Err("条件に合う文書が足りないため、問題を作れません。問題の数を減らすか、別のデータを選んでください。".to_owned())
}

/// 見本にする文書と、同じ分類の文書。どちらも検索結果から選ぶ。
fn topic(result: &SearchResult, categories: &[Option<usize>], seed: u32) -> Option<Answer> {
    let groups: Vec<Option<usize>> =
        result.hits.iter().map(|hit| hit.document.and_then(|document| categories[document])).collect();
    let same = |i: usize| -> Vec<usize> {
        (1..groups.len()).filter(|&k| k != i && groups[k].is_some() && groups[k] == groups[i]).collect()
    };
    let limit = MAX_SAME * (groups.len() - 1) as f64;
    split::shuffled(groups.len() - 1, seed).into_iter().map(|i| i + 1).find_map(|sample| {
        let answers = same(sample);
        (answers.len() >= MIN_SAME && answers.len() as f64 <= limit)
            .then_some(Answer { sample: Some(sample), choices: Vec::new(), answers })
    })
}

/// 件数の多い4つの説明語を選択肢にする。
fn reason(result: &SearchResult, seed: u32) -> Option<Answer> {
    let counts = count_keywords(result);
    if counts.len() < CHOICES {
        return None;
    }
    let (largest, second) = (counts[0].1 as f64, counts[1].1 as f64);
    if largest < MIN_LEAD * second || largest > MAX_LARGEST * (result.hits.len() - 1) as f64 {
        return None;
    }
    let order = split::shuffled(CHOICES, seed);
    let answers = order.iter().position(|&i| i == 0).into_iter().collect();
    Some(Answer { sample: None, choices: order.into_iter().map(|i| counts[i].0.to_owned()).collect(), answers })
}

/// クエリ文書を除いた、説明語ごとの件数。多い順に並び、同じ件数なら順位の高い文書の説明語を先にする。
fn count_keywords(result: &SearchResult) -> Vec<(&str, usize)> {
    let mut counts: Vec<(&str, usize)> = Vec::new();
    let mut positions: HashMap<&str, usize> = HashMap::new();
    for hit in result.hits.iter().filter(|hit| hit.document.is_some()) {
        let position = *positions.entry(&hit.keyword).or_insert(counts.len());
        match counts.get_mut(position) {
            Some((_, count)) => *count += 1,
            None => counts.push((&hit.keyword, 1)),
        }
    }
    counts.sort_by_key(|&(_, count)| std::cmp::Reverse(count));
    counts
}

fn question(app: &App, collection: &Collection, query: usize, result: &SearchResult, answer: Answer) -> Question {
    let dataset = &collection.dataset;
    let style = Style { fit: Fit::KeepAspect, stable: false, remove_overlaps: false, weighted_edges: false };
    let placement = app.place(result, GraphType::Knn, LayoutType::Kk, style, &[], Some(1));
    let (links, vocabulary) = result.links();
    let distance = graph::distances(&links, vocabulary);
    let similar = |i: usize| -> Vec<usize> {
        let mut near: Vec<usize> = (1..distance.len()).filter(|&k| k != i).collect();
        near.sort_by(|&a, &b| distance[i][a].total_cmp(&distance[i][b]).then(a.cmp(&b)));
        near.truncate(SIMILAR);
        near
    };
    let nodes = result.hits.iter().zip(&placement.points).enumerate().map(|(i, (hit, point))| {
        let document = hit.document.unwrap_or(query);
        Item {
            document: document + 1,
            text: dataset.texts[document].clone(),
            keyword: hit.keyword.clone(),
            contributions: Contribution::list(hit),
            similar: similar(i),
            x: point[0],
            y: point[1],
            r: layout::radius(i),
        }
    });
    let mut legend: Vec<String> =
        count_keywords(result).into_iter().take(COLORS).map(|(word, _)| word.to_owned()).collect();
    legend.sort();
    debug_assert!(answer.choices.iter().collect::<HashSet<_>>().iter().all(|word| legend.contains(word)));
    Question {
        nodes: nodes.collect(),
        edges: placement.edges().map(|(i, k, _)| [i, k]).collect(),
        legend,
        sample: answer.sample,
        choices: answer.choices,
        answers: answer.answers,
    }
}
