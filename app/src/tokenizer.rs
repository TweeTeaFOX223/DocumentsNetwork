//! 文章の前処理と分かち書き。

use std::borrow::Cow;

use lindera::dictionary::load_dictionary;
use lindera::mode::Mode;
use lindera::segmenter::Segmenter;

/// 取り除く記号。読点への置換後に処理するため、半角カンマは含まない。
const PUNCTUATION: &str =
    "!\"#$%&'()*+-./:;<=>?@[]^_{|}~「」〔〕“”〈〉『』【】＆＊・（）＄＃＠。、？！｀＋￥％■※";

pub struct Tokenizer(Segmenter);

impl Tokenizer {
    pub fn new() -> Result<Self, String> {
        let dictionary = load_dictionary("embedded://ipadic")
            .map_err(|e| format!("内蔵辞書を読み込めません: {e}"))?;
        Ok(Self(Segmenter::new(Mode::Normal, dictionary, None)))
    }

    /// 前処理をした上で、単語を半角空白で区切った文字列を返す。
    pub fn wakachi(&self, text: &str) -> Result<String, String> {
        let text = preprocess(text);
        let tokens = self
            .0
            .segment(Cow::Borrowed(&text))
            .map_err(|e| format!("分かち書きに失敗しました: {e}"))?;
        let words: Vec<&str> =
            tokens.iter().map(|t| t.surface.trim()).filter(|w| !w.is_empty()).collect();
        Ok(words.join(" "))
    }

    /// 話題の名前に使える単語(名詞か、2文字以上の英単語)かどうか。
    pub fn is_topic_word(&self, word: &str) -> bool {
        let characters = word.chars().count();
        if word.is_ascii() {
            return characters >= 2 && word.chars().all(|c| c.is_ascii_alphabetic());
        }
        // 1文字の単語は「犬」「車」などの漢字だけを使う
        if characters == 1 && !word.chars().all(|c| matches!(c, '\u{4e00}'..='\u{9fff}')) {
            return false;
        }
        let Ok(mut tokens) = self.0.segment(Cow::Borrowed(word)) else {
            return false;
        };
        // 外部で分かち書きした単語は、内蔵の辞書では複数の名詞に分かれることがある
        !tokens.is_empty()
            && tokens.iter_mut().all(|token| match token.details().as_slice() {
                ["名詞", kind, ..] => matches!(*kind, "一般" | "固有名詞" | "サ変接続" | "形容動詞語幹"),
                ["UNK", ..] => word.chars().all(char::is_alphabetic),
                _ => false,
            })
    }

    /// 複数の文書を、CPUのコア数に応じて並列に分かち書きする。
    pub fn wakachi_all(&self, documents: &[String]) -> Result<Vec<String>, String> {
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
        let size = documents.len().div_ceil(threads).max(1);
        std::thread::scope(|scope| {
            let workers: Vec<_> = documents
                .chunks(size)
                .map(|chunk| {
                    scope.spawn(move || {
                        chunk.iter().map(|d| self.wakachi(d)).collect::<Result<Vec<_>, _>>()
                    })
                })
                .collect();
            let mut result = Vec::with_capacity(documents.len());
            for worker in workers {
                result.extend(worker.join().map_err(|_| "分かち書きの処理が異常終了しました")??);
            }
            Ok(result)
        })
    }
}

/// 数字の連続を0に統一し、記号と改行を取り除き、英数字の前後を空白で区切る。
///
/// 英数字にはさまれた改行とタブは、英文の単語がつながらないように空白にする。日本語の文は、
/// 単語の途中で改行することがあるため、改行を取り除いてつなげる。
fn preprocess(text: &str) -> String {
    let mut zeroed = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '0'..='9' => {
                if !zeroed.ends_with('0') {
                    zeroed.push('0');
                }
            }
            _ => zeroed.push(c),
        }
    }
    let mut result = String::with_capacity(zeroed.len());
    let mut previous_is_alphanumeric = false;
    let mut after_break = false;
    for c in zeroed.to_lowercase().chars() {
        if matches!(c, ',' | '\t' | '\r' | '\n') || PUNCTUATION.contains(c) {
            after_break |= matches!(c, '\t' | '\r' | '\n');
            continue;
        }
        let is_alphanumeric = matches!(c, 'a'..='z' | '0'..='9');
        let is_space = matches!(c, ' ' | '\u{3000}');
        let is_next_word = after_break && is_alphanumeric;
        if (is_space || is_next_word || is_alphanumeric != previous_is_alphanumeric)
            && !result.ends_with(' ')
        {
            result.push(' ');
        }
        if !is_space {
            result.push(c);
        }
        previous_is_alphanumeric = is_alphanumeric;
        after_break = false;
    }
    result.trim().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 前処理は旧サーバーと同じ結果になる() {
        for (input, expected) in [
            ("2025年12月、\n発売！", "0 年 0 月発売"),
            ("iPhone15は「高い」", "iphone0 は高い"),
            ("A,B　 c", "ab c"),
            ("１２３", "１２３"),
            ("3.14と10,000", "00 と 00"),
            ("", ""),
        ] {
            assert_eq!(preprocess(input), expected, "入力: {input}");
        }
    }

    #[test]
    fn 英文の改行では単語をつなげない() {
        for (input, expected) in [
            ("nuclear power\nplants", "nuclear power plants"),
            ("the end.\r\n\r\nNext\tone", "the end next one"),
            ("\nstart", "start"),
            ("文書の検\n索", "文書の検索"),
        ] {
            assert_eq!(preprocess(input), expected, "入力: {input}");
        }
    }

    #[test]
    fn 分かち書きができる() {
        let tokenizer = Tokenizer::new().unwrap();
        assert_eq!(tokenizer.wakachi("すもももももももものうち。").unwrap(), "すもも も もも も もも の うち");
        assert_eq!(tokenizer.wakachi("a smart phone").unwrap(), "a smart phone");
        assert_eq!(tokenizer.wakachi("！？").unwrap(), "");
    }

    #[test]
    fn 話題の名前には名詞だけを使う() {
        let tokenizer = Tokenizer::new().unwrap();
        for word in ["映画", "犬", "スマートフォン", "android", "結婚"] {
            assert!(tokenizer.is_topic_word(word), "{word}");
        }
        for word in ["の", "する", "こと", "それ", "0", "a", "、", "走る", "さん", "ー"] {
            assert!(!tokenizer.is_topic_word(word), "{word}");
        }
    }

    #[test]
    fn 並列に処理しても順序が変わらない() {
        let tokenizer = Tokenizer::new().unwrap();
        let documents: Vec<String> = (0..100).map(|i| format!("文書{}", "犬".repeat(i))).collect();
        let expected: Vec<String> =
            documents.iter().map(|d| tokenizer.wakachi(d).unwrap()).collect();
        assert_eq!(tokenizer.wakachi_all(&documents).unwrap(), expected);
    }
}
