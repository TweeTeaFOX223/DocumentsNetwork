//! 検索対象の文書(uid.txt / doc.txt / wakachi.txt)の読み込み。

use std::path::Path;

use crate::search::Index;
use crate::tokenizer::Tokenizer;

pub struct Dataset {
    /// ファイル名またはタイトル
    pub names: Vec<String>,
    /// 原文
    pub texts: Vec<String>,
    pub index: Index,
    /// `wakachi.txt`がなく、`doc.txt`から分かち書きを生成したかどうか
    pub generated: bool,
}

impl Dataset {
    /// `wakachi.txt`があれば使い、なければ`doc.txt`から分かち書きを生成する。
    pub fn load(directory: &Path, tokenizer: &Tokenizer) -> Result<Self, String> {
        let names: Vec<String> =
            read_lines(&directory.join("uid.txt"))?.iter().map(|l| parse_name(l)).collect();
        let texts = read_lines(&directory.join("doc.txt"))?;
        if texts.is_empty() {
            return Err(format!("{}に文書がありません。", directory.join("doc.txt").display()));
        }
        let wakachi = directory.join("wakachi.txt");
        let generated = !wakachi.exists();
        let documents =
            if generated { tokenizer.wakachi_all(&texts)? } else { read_lines(&wakachi)? };
        if names.len() != texts.len() || documents.len() != texts.len() {
            return Err(format!(
                "データの行数が一致しません(uid.txt: {}行、doc.txt: {}行、wakachi.txt: {}行)。\n\
                 同じ行番号が同じ文書を指すように揃えてください。",
                names.len(),
                texts.len(),
                documents.len()
            ));
        }
        let index = Index::new(documents.iter().map(String::as_str));
        Ok(Self { names, texts, index, generated })
    }
}

fn read_lines(path: &Path) -> Result<Vec<String>, String> {
    let text = std::fs::read_to_string(path)
        .map_err(|e| format!("{}を読み込めません: {e}", path.display()))?;
    Ok(text.trim_start_matches('\u{feff}').lines().map(str::to_owned).collect())
}

/// 「カテゴリー番号 名前」の形式から名前を取り出す。番号がなければ全体を名前とみなす。
pub fn parse_name(line: &str) -> String {
    match line.trim().split_once(char::is_whitespace) {
        Some((category, name)) if category.parse::<i64>().is_ok() => name.trim().to_owned(),
        _ => line.trim().to_owned(),
    }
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

    fn directory(name: &str, files: &[(&str, &str)]) -> std::path::PathBuf {
        let path = std::env::temp_dir()
            .join(format!("documents-network-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&path).unwrap();
        for (file, text) in files {
            std::fs::write(path.join(file), text).unwrap();
        }
        path
    }

    #[test]
    fn 分かち書きがなければ生成する() {
        let path = directory(
            "generate",
            &[("uid.txt", "\u{feff}1 a\r\n1 b\r\n"), ("doc.txt", "犬が走る\r\n猫が鳴く\r\n")],
        );
        let data = Dataset::load(&path, &Tokenizer::new().unwrap()).unwrap();
        std::fs::remove_dir_all(&path).unwrap();
        assert!(data.generated);
        assert_eq!(data.names, ["a", "b"]);
        assert_eq!(data.texts, ["犬が走る", "猫が鳴く"]);
        assert_eq!(data.index.search("猫", 10).hits.len(), 2);
    }

    #[test]
    fn 行数が違えばエラーにする() {
        let path = directory(
            "mismatch",
            &[("uid.txt", "1 a\n"), ("doc.txt", "犬\n猫\n"), ("wakachi.txt", "犬\n猫\n")],
        );
        let error = Dataset::load(&path, &Tokenizer::new().unwrap()).err().unwrap();
        std::fs::remove_dir_all(&path).unwrap();
        assert!(error.contains("uid.txt: 1行、doc.txt: 2行"), "{error}");
    }
}
