//! 論文のLaTeXのソースから、検索に使う本文を取り出す。
//!
//! 組版の結果を再現するものではない。数式、表、図、引用、参考文献を除き、文章だけを残す。

/// 中身ごと取り除く環境(末尾の「*」は除いて比べる)。
const SKIPPED_ENVIRONMENTS: &[&str] = &[
    "algorithm", "algorithmic", "align", "alignat", "array", "avm", "biography", "cases", "dependency", "displaymath",
    "eqnarray", "equation", "figure", "flalign", "gather", "lstlisting", "math", "multline", "picture", "tabbing",
    "table", "tabular", "tabularx", "thebibliography", "tikzpicture", "verbatim", "wrapfigure", "wraptable",
];

/// 引数ごと取り除く命令。名前に`cite`か`ref`を含む命令も、同じように取り除く。
const SKIPPED_COMMANDS: &[&str] = &[
    "addtocounter", "addtolength", "affiref", "atari", "bibliography", "bibliographystyle", "captionsetup", "color",
    "def", "documentclass", "documentstyle", "epsfbox", "epsfile", "footnotemark", "headauthor", "headtitle", "hskip",
    "hspace", "include", "includegraphics", "input", "kern", "label", "newcommand", "newtheorem", "pagestyle",
    "psfig", "renewcommand", "setcounter", "setlength", "thispagestyle", "url", "usepackage", "vskip", "vspace",
];

/// 1つ目の引数だけを取り除く命令(色や大きさの指定)。
const FIRST_ARGUMENT_SKIPPED: &[&str] = &["fontsize", "href", "parbox", "raisebox", "resizebox", "scalebox", "textcolor"];

/// 論文1本を「題名、要旨、本文」の順につなげる。本文が見つからなければ`None`。
pub fn article(source: &str) -> Option<String> {
    let source = without_comments(source);
    let first = |names: &[&str]| {
        names.iter().filter_map(|name| argument_of(&source, name)).map(plain_text).find(|text| !text.is_empty())
    };
    let title = first(&["jtitle", "title", "etitle"]).unwrap_or_default().replace('\n', " ");
    let summary = first(&["jabstract", "abstract", "eabstract"]).unwrap_or_default();

    let start = source.find("\\section")?;
    let body = &source[start..];
    let end = ["\\begin{thebibliography}", "\\bibliography{", "\\begin{biography}", "\\end{document}"]
        .iter()
        .filter_map(|mark| body.find(mark))
        .min()
        .unwrap_or(body.len());
    let body = plain_text(&body[..end]);
    if body.is_empty() {
        return None;
    }
    let parts = [title, summary, body];
    Some(parts.iter().filter(|part| !part.is_empty()).map(String::as_str).collect::<Vec<_>>().join("\n"))
}

/// `%`から行末までを、改行ごと取り除く。次の行が空行なら、段落の区切りになるように改行を残す。
fn without_comments(source: &str) -> String {
    let mut result = String::with_capacity(source.len());
    let mut lines = source.split_inclusive('\n').peekable();
    while let Some(line) = lines.next() {
        let mut escaped = false;
        let comment = line.char_indices().find(|&(_, c)| {
            let found = c == '%' && !escaped;
            escaped = c == '\\' && !escaped;
            found
        });
        let Some((at, _)) = comment else {
            result.push_str(line);
            continue;
        };
        result.push_str(&line[..at]);
        if lines.peek().is_some_and(|next| next.trim().is_empty()) {
            result.push('\n');
        }
    }
    result
}

/// `\name{...}`の中身。`\title`を探すときに、`\titlepage`などは対象にしない。
fn argument_of<'a>(source: &'a str, name: &str) -> Option<&'a str> {
    let command = format!("\\{name}");
    source.match_indices(&command).find_map(|(at, _)| {
        let rest = source[at + command.len()..].trim_start();
        rest.starts_with('{').then(|| &rest[1..group_end(rest, '{', '}').max(2) - 1])
    })
}

/// `open`で始まる文字列の、対応する`close`の直後の位置。閉じていなければ、最後の文字を閉じ括弧とみなす。
fn group_end(text: &str, open: char, close: char) -> usize {
    let (mut depth, mut escaped) = (0_usize, false);
    for (at, c) in text.char_indices() {
        if escaped {
            escaped = false;
        } else if c == '\\' {
            escaped = true;
        } else if c == open {
            depth += 1;
        } else if c == close {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                return at + c.len_utf8();
            }
        }
    }
    text.len()
}

/// 命令の後に続く引数を、最大`braces`個読み飛ばす。角括弧の引数は数に含めない。
fn skip_arguments(mut rest: &str, mut braces: usize) -> &str {
    loop {
        let next = rest.trim_start_matches([' ', '\t']);
        if next.starts_with('[') {
            rest = &next[group_end(next, '[', ']')..];
        } else if braces > 0 && next.starts_with('{') {
            rest = &next[group_end(next, '{', '}')..];
            braces -= 1;
        } else {
            return rest;
        }
    }
}

/// `mark`の直後まで読み飛ばす。見つからなければ、次の空行まで。
fn skip_past<'a>(rest: &'a str, mark: &str) -> &'a str {
    let paragraph = rest.find("\n\n").unwrap_or(rest.len());
    match rest.find(mark) {
        Some(at) if at <= paragraph || mark.starts_with("\\end{") => &rest[at + mark.len()..],
        _ => &rest[paragraph..],
    }
}

fn plain_text(source: &str) -> String {
    let source = source.replace("\r\n", "\n");
    let mut rest = source.as_str();
    let mut out = String::with_capacity(source.len());
    while let Some(c) = rest.chars().next() {
        rest = &rest[c.len_utf8()..];
        match c {
            '\\' => rest = command(rest, &mut out),
            '$' => {
                let double = rest.starts_with('$');
                rest = if double { skip_past(&rest[1..], "$$") } else { skip_past(rest, "$") };
                out.push(' ');
            }
            '{' | '}' => {}
            '~' | '&' | '\t' => out.push(' '),
            _ => out.push(c),
        }
    }
    join_lines(&out)
}

/// `\`の後を処理し、残りを返す。
fn command<'a>(rest: &'a str, out: &mut String) -> &'a str {
    let length = rest.find(|c: char| !c.is_ascii_alphabetic()).unwrap_or(rest.len());
    if length == 0 {
        let Some(symbol) = rest.chars().next() else { return rest };
        let after = &rest[symbol.len_utf8()..];
        return match symbol {
            '[' => skip_past(after, "\\]"),
            '(' => skip_past(after, "\\)"),
            '%' | '&' | '#' | '$' | '_' | '{' | '}' => {
                out.push(symbol);
                after
            }
            // アクセント記号は除き、文字だけを残す
            '\'' | '`' | '"' | '^' | '~' | '=' | '.' => after,
            '\\' => {
                out.push(' ');
                skip_arguments(after, 0)
            }
            _ => {
                out.push(' ');
                after
            }
        };
    }
    let (name, after) = rest.split_at(length);
    let after = after.strip_prefix('*').unwrap_or(after);
    let argument = after.strip_prefix('{').and_then(|inner| inner.split_once('}'));
    match name {
        "begin" => {
            let Some((environment, inner)) = argument else { return after };
            let base = environment.trim_end_matches('*');
            if SKIPPED_ENVIRONMENTS.contains(&base) {
                out.push('\n');
                return skip_past(inner, &format!("\\end{{{environment}}}"));
            }
            out.push('\n');
            skip_arguments(inner, 0)
        }
        "end" => {
            out.push('\n');
            argument.map_or(after, |(_, inner)| inner)
        }
        "section" | "subsection" | "subsubsection" | "paragraph" | "subparagraph" => {
            out.push_str("\n\n");
            let after = skip_arguments(after, 0);
            if !after.starts_with('{') {
                return after;
            }
            let end = group_end(after, '{', '}');
            out.push_str(&plain_text(&after[..end]));
            out.push_str("\n\n");
            &after[end..]
        }
        "item" => {
            out.push_str("\n\n");
            skip_arguments(after, 0)
        }
        "par" => {
            out.push_str("\n\n");
            after
        }
        "verb" => {
            let Some(mark) = after.chars().next() else { return after };
            after[mark.len_utf8()..].split_once(mark).map_or(after, |(_, inner)| inner)
        }
        _ if name.contains("cite") || name.contains("ref") || SKIPPED_COMMANDS.contains(&name) => {
            skip_arguments(after, usize::MAX)
        }
        _ if FIRST_ARGUMENT_SKIPPED.contains(&name) => skip_arguments(after, 1),
        // 書体などの命令は、名前だけを除いて中身を残す。「{\it word}」の空白も命令の一部
        _ => skip_arguments(after, 0).trim_start_matches(' '),
    }
}

/// 段落の中の改行をつなげる。英数字の間には空白を入れ、日本語はそのままつなげる。
fn join_lines(text: &str) -> String {
    let mut paragraphs: Vec<String> = Vec::new();
    let mut current = String::new();
    for line in text.lines() {
        let line = line.split(' ').filter(|word| !word.is_empty()).collect::<Vec<_>>().join(" ");
        if line.is_empty() {
            paragraphs.push(std::mem::take(&mut current));
            continue;
        }
        if current.ends_with(|c: char| c.is_ascii()) && line.starts_with(|c: char| c.is_ascii()) {
            current.push(' ');
        }
        current.push_str(&line);
    }
    paragraphs.push(current);
    paragraphs.retain(|paragraph| paragraph.chars().any(char::is_alphanumeric));
    paragraphs.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 題名と要旨と本文を取り出す() {
        let source = "\\documentclass{jnlp}\n\\title{本の\\\\題名\\thanks{注}}\n\\etitle{English}\n\
                      \\jabstract{%\n要旨である．\n続く．}\n\\begin{document}\n\\maketitle\n\
                      \\section{はじめに}\\label{sec:a}\n日本語の文が\n続く\\cite[p.~3]{a,b}．% 注釈\n\n\
                      An English\nsentence with {\\it emphasis} and 50\\% caf\\'e.\n\
                      \\begin{table}[t]\\caption{表}\\begin{tabular}{l}x\\end{tabular}\\end{table}\n\
                      \\begin{itemize}\n\\item 一つ目\n\\item[(b)] 二つ目$x_{1}$の値\n\\end{itemize}\n\
                      \\begin{equation}y=1\\end{equation}\n\\textcolor{red}{赤い}文字は\\ref{sec:a}節\n\
                      \\bibliography{x}\n\\section{後}\n\\end{document}\n";
        assert_eq!(
            article(source).unwrap(),
            "本の 題名注\n要旨である．続く．\nはじめに\n日本語の文が続く．\n\
             An English sentence with emphasis and 50% cafe.\n一つ目\n二つ目 の値\n赤い文字は節"
        );
    }

    #[test]
    fn 閉じていない括弧や環境があっても止まらない() {
        for source in ["\\section{", "\\section{題}本文\\begin{table}表", "\\section{題}本文$x", "\\section{題}本文\\", "\\title{\\section{題}本文\\verb"] {
            let _ = article(source);
        }
        assert_eq!(article("\\section{題}\n本文$x\n\n次の段落").unwrap(), "題\n本文\n次の段落");
        assert_eq!(article("章のない文書"), None);
    }
}
