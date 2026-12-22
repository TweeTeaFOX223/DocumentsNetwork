//! 読み込んだデータの検証。起動時と`check`コマンドで使う。
//!
//! 検索できないデータは読み込みの時点でエラーにする([`crate::dataset`])。
//! ここでは、検索はできるが確認した方がよい点を警告として集める。

use std::collections::HashMap;
use std::fmt;

use serde::Serialize;
use utoipa::ToSchema;

use crate::dataset::Source;
use crate::overview::MAX_GROUPS;
use crate::search::Index;
use crate::tokenizer::Tokenizer;

/// 警告ごとに示す例の数
pub const EXAMPLES: usize = 5;
/// `wakachi.txt`と内蔵の解析器の区切り方を比べる文書の数
const AGREEMENT_SAMPLES: usize = 200;
/// 一致率がこれを下回れば警告する。付属のデータは約0.9
const LOW_AGREEMENT: f64 = 0.8;
/// 1文書の一致率がこれを下回れば、例として示す。行がずれていると、ほとんどの文書がこれを下回る
const LOW_DOCUMENT_AGREEMENT: f64 = 0.5;

/// 検証の結果。
#[derive(Clone, Debug, Default, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    /// 形式(`lines`、`folder`、`csv`、`json`)
    pub format: &'static str,
    pub format_label: &'static str,
    pub documents: usize,
    /// 単語の種類
    pub vocabulary: usize,
    /// 1文書あたりの単語数の平均
    pub average_words: f64,
    /// 分かち書きを内蔵の解析器で生成したかどうか
    pub generated: bool,
    /// `wakachi.txt`の単語のうち、内蔵の解析器でも同じ単語になった割合(最大200文書で計算)
    pub agreement: Option<f64>,
    /// ほとんどの文書が、日本語の文字を含まない英字の文章かどうか。画面の例文の言語を選ぶのに使う
    pub latin_text: bool,
    /// データに含まれる分類と文書数(多い順)。データが分類を持たなければ空
    pub categories: Vec<Category>,
    /// 読み込みと検証にかかった秒数
    pub seconds: f64,
    pub warnings: Vec<Warning>,
}

/// 分類と、その分類の文書数。
#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct Category {
    pub name: String,
    pub documents: usize,
}

/// 1種類の警告。
#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct Warning {
    /// 警告の種類を表す識別子(例: `duplicate_text`)
    pub code: &'static str,
    pub message: String,
    /// 該当する文書(または組)の数
    pub count: usize,
    /// 該当する場所の例(最大5件)
    pub examples: Vec<String>,
    /// `count`の単位(件、組)
    pub unit: &'static str,
}

impl Warning {
    pub fn new(code: &'static str, message: String, items: Vec<String>) -> Self {
        let count = items.len();
        let examples = items.into_iter().take(EXAMPLES).collect();
        Self { code, message, count, examples, unit: "件" }
    }

    /// `count`の単位を変える(文書の組を数える警告は「組」、分類を数える警告は「種類」)。
    fn counted_in(self, unit: &'static str) -> Self {
        Self { unit, ..self }
    }
}

/// `documents`は、各文書の単語を空白で区切ったもの(`wakachi.txt`または生成したもの)。
pub fn inspect(
    source: &Source,
    documents: &[String],
    index: &Index,
    tokenizer: &Tokenizer,
    generated: bool,
) -> Result<Report, String> {
    let n = source.texts.len();
    // 例に示す文書の表し方。名前が場所と同じ(フォルダ形式)なら名前だけにする
    let label = |i: usize| {
        let (location, name) = (&source.locations[i], &source.names[i]);
        if name.is_empty() || name == location {
            location.clone()
        } else {
            format!("{location}「{name}」")
        }
    };
    let words: Vec<usize> = documents.iter().map(|d| d.split_ascii_whitespace().count()).collect();
    let mut warnings = source.warnings.clone();

    let empty: Vec<usize> = (0..n).filter(|&i| source.texts[i].trim().is_empty()).collect();
    if !empty.is_empty() {
        warnings.push(Warning::new(
            "empty_text",
            format!("本文が空の文書が{}件あります。検索では見つかりません。", empty.len()),
            empty.iter().map(|&i| label(i)).collect(),
        ));
    }
    let no_words: Vec<usize> =
        (0..n).filter(|&i| words[i] == 0 && !source.texts[i].trim().is_empty()).collect();
    if !no_words.is_empty() {
        warnings.push(Warning::new(
            "no_words",
            format!(
                "単語が1つもない文書が{}件あります(記号だけの文書など)。検索では見つかりません。",
                no_words.len()
            ),
            no_words.iter().map(|&i| label(i)).collect(),
        ));
    }
    let unnamed: Vec<String> =
        (0..n).filter(|&i| source.names[i].is_empty()).map(|i| source.locations[i].clone()).collect();
    if !unnamed.is_empty() {
        warnings.push(Warning::new(
            "empty_name",
            format!(
                "名前が空の文書が{}件あります。画面では、名前の代わりに場所(行番号など)を表示します。",
                unnamed.len()
            ),
            unnamed,
        ));
    }

    let same_names = duplicates(&source.names, |i| !source.names[i].is_empty());
    if !same_names.is_empty() {
        warnings.push(Warning::new(
            "duplicate_name",
            format!("名前が同じ文書が{}組あります。画面では区別できません。", same_names.len()),
            same_names
                .iter()
                .map(|group| {
                    let places = list_group(group, |i| source.locations[i].clone());
                    format!("「{}」: {places}", source.names[group[0]])
                })
                .collect(),
        )
        .counted_in("組"));
    }
    let trimmed: Vec<String> = source.texts.iter().map(|t| t.trim().to_owned()).collect();
    let same_texts = duplicates(&trimmed, |i| !trimmed[i].is_empty());
    if !same_texts.is_empty() {
        warnings.push(Warning::new(
            "duplicate_text",
            format!(
                "本文が完全に同じ文書が{}組あります。検索結果に同じ内容の文書が並びます。",
                same_texts.len()
            ),
            same_texts
                .iter()
                .map(|group| list_group(group, label))
                .collect(),
        )
        .counted_in("組"));
    }

    let mut agreement = None;
    if !generated {
        let (overall, low) = compare_wakachi(&source.texts, documents, tokenizer)?;
        agreement = overall;
        if overall.is_some_and(|a| a < LOW_AGREEMENT) {
            warnings.push(Warning::new(
                "low_agreement",
                format!(
                    "wakachi.txtと内蔵の解析器で、単語の区切り方が大きく異なります(一致率{:.1}%)。\
                     クエリ文書は内蔵の解析器で区切るため、似た文書が見つかりにくくなります。\
                     行がずれていないか確認してください。wakachi.txtを削除すると、起動時に内蔵の解析器で生成します。",
                    overall.unwrap_or(0.0) * 100.0
                ),
                low.iter().map(|&(i, a)| format!("{}: 一致率{:.0}%", label(i), a * 100.0)).collect(),
            ));
        }
    }

    let mut categories = Vec::new();
    if let Some(values) = &source.categories {
        let mut counts: HashMap<&str, usize> = HashMap::new();
        for value in values.iter().filter(|v| !v.is_empty()) {
            *counts.entry(value).or_default() += 1;
        }
        categories = counts
            .into_iter()
            .map(|(name, documents)| Category { name: name.to_owned(), documents })
            .collect();
        categories.sort_by(|a, b| b.documents.cmp(&a.documents).then(a.name.cmp(&b.name)));
        let missing: Vec<usize> = (0..n).filter(|&i| values[i].is_empty()).collect();
        if !missing.is_empty() {
            warnings.push(Warning::new(
                "missing_category",
                format!(
                    "分類のない文書が{}件あります。地図では「その他」にまとめます。",
                    missing.len()
                ),
                missing.iter().map(|&i| label(i)).collect(),
            ));
        }
        if categories.len() == 1 && missing.is_empty() {
            warnings.push(Warning::new(
                "single_category",
                "分類が1種類だけのため、地図では色分けしません。".to_owned(),
                Vec::new(),
            ));
        }
        if categories.len() > MAX_GROUPS {
            warnings.push(Warning::new(
                "many_categories",
                format!(
                    "分類が{}種類あります。地図の凡例には文書の多い{}種類を表示し、残りは「その他」にまとめます。",
                    categories.len(),
                    MAX_GROUPS - 1
                ),
                categories[MAX_GROUPS - 1..].iter().map(|c| c.name.clone()).collect(),
            )
            .counted_in("種類"));
        }
    }

    Ok(Report {
        format: source.format.code(),
        format_label: source.format.label(),
        documents: n,
        vocabulary: index.vocabulary(),
        average_words: words.iter().sum::<usize>() as f64 / n.max(1) as f64,
        generated,
        agreement,
        categories,
        latin_text: is_latin(&source.texts),
        seconds: 0.0,
        warnings,
    })
}

/// 1組の文書を「、」で並べる。同じ短文が何万件もあるデータで長くなりすぎないように、
/// `EXAMPLES`件を超える分は件数だけにする。
fn list_group(group: &[usize], label: impl Fn(usize) -> String) -> String {
    let shown: Vec<String> = group.iter().take(EXAMPLES).map(|&i| label(i)).collect();
    let rest = group.len() - shown.len();
    let rest = if rest > 0 { format!("、ほか{}件", thousands(rest)) } else { String::new() };
    shown.join("、") + &rest
}

/// 同じ値を持つ文書の組(2件以上)を、最初に現れた順に返す。`include`が偽の文書は数えない。
fn duplicates(values: &[String], include: impl Fn(usize) -> bool) -> Vec<Vec<usize>> {
    let mut positions: HashMap<&str, Vec<usize>> = HashMap::new();
    for (i, value) in values.iter().enumerate().filter(|&(i, _)| include(i)) {
        positions.entry(value).or_default().push(i);
    }
    let mut groups: Vec<Vec<usize>> = positions.into_values().filter(|g| g.len() > 1).collect();
    groups.sort_by_key(|g| g[0]);
    groups
}

/// `wakachi.txt`の単語のうち、内蔵の解析器で区切っても現れる単語の割合を求める。
///
/// 全体の一致率と、一致率の低い文書(低い順)を返す。文書が多いときは、均等に間引いて比べる。
/// `wakachi.txt`で品詞を絞り込んでいても下がらないように、`wakachi.txt`の単語を基準にする。
fn compare_wakachi(
    texts: &[String],
    supplied: &[String],
    tokenizer: &Tokenizer,
) -> Result<(Option<f64>, Vec<(usize, f64)>), String> {
    let n = texts.len();
    let samples: Vec<usize> = if n <= AGREEMENT_SAMPLES {
        (0..n).collect()
    } else {
        (0..AGREEMENT_SAMPLES).map(|k| k * n / AGREEMENT_SAMPLES).collect()
    };
    let sampled: Vec<String> = samples.iter().map(|&i| texts[i].clone()).collect();
    let generated = tokenizer.wakachi_all(&sampled)?;

    let (mut matched, mut total) = (0, 0);
    let mut low = Vec::new();
    for (&i, builtin) in samples.iter().zip(&generated) {
        let mut counts: HashMap<&str, usize> = HashMap::new();
        for word in builtin.split_ascii_whitespace() {
            *counts.entry(word).or_default() += 1;
        }
        let (mut hit, mut words) = (0, 0);
        for word in supplied[i].split_ascii_whitespace() {
            words += 1;
            if let Some(count) = counts.get_mut(word).filter(|c| **c > 0) {
                *count -= 1;
                hit += 1;
            }
        }
        if words == 0 {
            continue;
        }
        let rate = hit as f64 / words as f64;
        if rate < LOW_DOCUMENT_AGREEMENT {
            low.push((i, rate));
        }
        matched += hit;
        total += words;
    }
    low.sort_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)));
    Ok(((total > 0).then(|| matched as f64 / total as f64), low))
}

/// 3桁ごとにカンマを入れる。
pub fn thousands(n: usize) -> String {
    let digits = n.to_string();
    let mut result = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            result.push(',');
        }
        result.push(c);
    }
    result
}

/// 画面に表示する分類の数
const SHOWN_CATEGORIES: usize = 10;

/// 日本語の文字を含まない英字の文書が、空でない文書の95%以上あるかどうか。
/// 一部に日本語が混ざる英語のデータも、英語として扱う。
fn is_latin(texts: &[String]) -> bool {
    let is_japanese = |c: char| {
        matches!(c, '\u{3040}'..='\u{30ff}' | '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}' | '\u{ff66}'..='\u{ff9f}')
    };
    let (mut latin, mut total) = (0, 0);
    for text in texts.iter().filter(|text| !text.trim().is_empty()) {
        total += 1;
        latin += usize::from(!text.contains(is_japanese) && text.contains(|c: char| c.is_ascii_alphabetic()));
    }
    total > 0 && latin * 100 >= total * 95
}

impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "形式: {}", self.format_label)?;
        writeln!(
            f,
            "文書数: {}件、単語の種類: {}語、1文書あたりの単語数: 平均{:.1}語",
            thousands(self.documents),
            thousands(self.vocabulary),
            self.average_words
        )?;
        match self.agreement {
            _ if self.generated => writeln!(f, "分かち書き: 内蔵の解析器で生成しました")?,
            Some(a) => writeln!(
                f,
                "分かち書き: wakachi.txtを使用(内蔵の解析器との一致率: {:.1}%)",
                a * 100.0
            )?,
            None => writeln!(f, "分かち書き: wakachi.txtを使用")?,
        }
        if self.categories.is_empty() {
            writeln!(f, "分類: なし(地図では、名前から推定します)")?;
        } else {
            let shown: Vec<String> = self
                .categories
                .iter()
                .take(SHOWN_CATEGORIES)
                .map(|c| format!("{} {}件", c.name, thousands(c.documents)))
                .collect();
            let rest = self.categories.len().saturating_sub(SHOWN_CATEGORIES);
            let rest = if rest > 0 { format!("、ほか{rest}種類") } else { String::new() };
            writeln!(f, "分類: {}種類({}{rest})", self.categories.len(), shown.join("、"))?;
        }
        writeln!(f, "読み込みにかかった時間: {:.2}秒", self.seconds)?;
        if self.warnings.is_empty() {
            return writeln!(f, "警告: なし");
        }
        writeln!(f, "警告: {}種類", self.warnings.len())?;
        for warning in &self.warnings {
            writeln!(f, "  - {}", warning.message)?;
            for example in &warning.examples {
                writeln!(f, "      {example}")?;
            }
            if warning.count > warning.examples.len() {
                let rest = thousands(warning.count - warning.examples.len());
                writeln!(f, "      ほか{rest}{}", warning.unit)?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dataset::Format;

    fn source(names: &[&str], texts: &[&str], categories: Option<&[&str]>) -> Source {
        Source {
            format: Format::Csv,
            path: "documents.csv".into(),
            names: names.iter().map(|s| s.to_string()).collect(),
            texts: texts.iter().map(|s| s.to_string()).collect(),
            categories: categories.map(|c| c.iter().map(|s| s.to_string()).collect()),
            locations: (0..texts.len()).map(|i| format!("{}行目", i + 2)).collect(),
            wakachi: None,
            warnings: Vec::new(),
        }
    }

    #[test]
    fn 英字だけの文書がほとんどなら英語のデータとみなす() {
        let texts = |english: usize, japanese: usize| -> Vec<String> {
            let mut texts = vec!["Dogs run in the park.".to_owned(); english];
            texts.extend(vec!["iPhoneが発売された".to_owned(); japanese]);
            texts.push(" ".to_owned());
            texts
        };
        for (english, japanese, expected) in [(1, 0, true), (95, 5, true), (94, 6, false), (0, 3, false), (0, 0, false)] {
            assert_eq!(is_latin(&texts(english, japanese)), expected, "{english}, {japanese}");
        }
        assert!(!is_latin(&["2026 !!".to_owned()]), "英字がない");
    }

    fn run(source: &Source, supplied: Option<&[&str]>) -> Report {
        let tokenizer = Tokenizer::new().unwrap();
        let documents: Vec<String> = match supplied {
            Some(words) => words.iter().map(|s| s.to_string()).collect(),
            None => tokenizer.wakachi_all(&source.texts).unwrap(),
        };
        let index = Index::new(documents.iter().map(String::as_str));
        inspect(source, &documents, &index, &tokenizer, supplied.is_none()).unwrap()
    }

    fn warning<'a>(report: &'a Report, code: &str) -> Option<&'a Warning> {
        report.warnings.iter().find(|w| w.code == code)
    }

    #[test]
    fn 問題がなければ警告しない() {
        let report = run(&source(&["a", "b"], &["犬が走る", "猫が鳴く"], None), None);
        assert!(report.warnings.is_empty(), "{report}");
        assert_eq!(report.documents, 2);
        assert!(report.to_string().contains("警告: なし"));
    }

    #[test]
    fn 空の本文と単語のない本文と重複を見つける() {
        let report = run(
            &source(
                &["a", "b", "a", "", "e"],
                &["犬が走る", "  ", "犬が走る", "！？。", "猫が鳴く"],
                None,
            ),
            None,
        );
        assert_eq!(warning(&report, "empty_text").unwrap().examples, ["3行目「b」"]);
        assert_eq!(warning(&report, "no_words").unwrap().examples, ["5行目"]);
        assert_eq!(warning(&report, "empty_name").unwrap().examples, ["5行目"]);
        assert_eq!(warning(&report, "duplicate_name").unwrap().examples, ["「a」: 2行目、4行目"]);
        assert_eq!(
            warning(&report, "duplicate_text").unwrap().examples,
            ["2行目「a」、4行目「a」"]
        );
    }

    #[test]
    fn 同じ文書が多くても例は長くならない() {
        let report = run(&source(&["名無し"; 2000], &["草"; 2000], None), None);
        let name = warning(&report, "duplicate_name").unwrap();
        assert_eq!(name.count, 1);
        assert_eq!(name.examples, ["「名無し」: 2行目、3行目、4行目、5行目、6行目、ほか1,995件"]);
        let text = &warning(&report, "duplicate_text").unwrap().examples;
        assert_eq!(text.len(), 1);
        assert!(text[0].ends_with("6行目「名無し」、ほか1,995件"), "{}", text[0]);

        let report = run(&source(&["a"; 5], &["草"; 5], None), None);
        assert_eq!(warning(&report, "duplicate_name").unwrap().examples, ["「a」: 2行目、3行目、4行目、5行目、6行目"]);
    }

    #[test]
    fn 行がずれた分かち書きは一致率が低い() {
        let texts = ["犬が公園を走る", "猫が屋根で鳴く", "馬が草を食べる"];
        let good = run(
            &source(&["a", "b", "c"], &texts, None),
            Some(&["犬 が 公園 を 走る", "猫 が 屋根 で 鳴く", "馬 が 草 を 食べる"]),
        );
        assert_eq!(good.agreement, Some(1.0));
        assert!(warning(&good, "low_agreement").is_none());

        let shifted = run(
            &source(&["a", "b", "c"], &texts, None),
            Some(&["馬 が 草 を 食べる", "犬 が 公園 を 走る", "猫 が 屋根 で 鳴く"]),
        );
        assert!(shifted.agreement.unwrap() < 0.5);
        let low = warning(&shifted, "low_agreement").unwrap();
        assert_eq!(low.count, 3);
    }

    #[test]
    fn 分類の欠けと数を確かめる() {
        let report =
            run(&source(&["a", "b", "c"], &["犬", "猫", "馬"], Some(&["動物", "", "動物"])), None);
        assert_eq!(warning(&report, "missing_category").unwrap().examples, ["3行目「b」"]);
        assert!(warning(&report, "single_category").is_none());
        assert_eq!(report.categories[0].name, "動物");
        assert_eq!(report.categories[0].documents, 2);

        let names: Vec<String> = (0..25).map(|i| format!("d{i}")).collect();
        let texts: Vec<String> = (0..25).map(|i| format!("文書{i}")).collect();
        let categories: Vec<String> = (0..25).map(|i| format!("分類{i:02}")).collect();
        fn as_str(v: &[String]) -> Vec<&str> {
            v.iter().map(String::as_str).collect()
        }
        let report = run(
            &source(&as_str(&names), &as_str(&texts), Some(&as_str(&categories))),
            None,
        );
        let many = warning(&report, "many_categories").unwrap();
        assert_eq!(many.count, 25 - (MAX_GROUPS - 1));
    }

    #[test]
    fn 数値を3桁ごとに区切る() {
        assert_eq!(thousands(7), "7");
        assert_eq!(thousands(7368), "7,368");
        assert_eq!(thousands(1234567), "1,234,567");
    }
}
