//! `check`コマンド(サーバーを起動せずにデータを検証する)を、実行ファイルを動かして確かめる。

use std::path::PathBuf;
use std::process::Command;

use serde_json::Value;

/// テスト用のフォルダに`files`を置く。
fn directory(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let path = std::env::temp_dir()
        .join(format!("documents-network-check-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path).unwrap();
    for (file, text) in files {
        std::fs::write(path.join(file), text).unwrap();
    }
    path
}

/// `check`を実行し、終了コードと`--report`のJSONを返す。
fn check(path: &PathBuf, extra: &[&str]) -> (i32, Value) {
    let report = path.join("report.json");
    let status = Command::new(env!("CARGO_BIN_EXE_documents-network"))
        .arg("check")
        .arg("--data")
        .arg(path)
        .arg("--report")
        .arg(&report)
        .args(extra)
        .output()
        .unwrap()
        .status;
    let json = serde_json::from_str(&std::fs::read_to_string(&report).unwrap()).unwrap();
    (status.code().unwrap(), json)
}

#[test]
fn 問題がなければ0を返す() {
    let path = directory("ok", &[("documents.csv", "name,text\na,犬が走る\nb,猫が鳴く\n")]);
    let (code, json) = check(&path, &["--strict"]);
    std::fs::remove_dir_all(&path).unwrap();
    assert_eq!(code, 0);
    assert_eq!(json["ok"], true);
    assert_eq!(json["report"]["documents"], 2);
    assert_eq!(json["report"]["format"], "csv");
}

#[test]
fn 警告はstrictのときだけ失敗にする() {
    let path = directory("warn", &[("documents.csv", "name,text\na,犬が走る\nb,犬が走る\n")]);
    let (code, json) = check(&path, &[]);
    let (strict, strict_json) = check(&path, &["--strict"]);
    std::fs::remove_dir_all(&path).unwrap();
    assert_eq!(code, 0);
    assert_eq!(json["report"]["warnings"][0]["code"], "duplicate_text");
    assert_eq!(json["report"]["warnings"][0]["unit"], "組");
    assert_eq!(strict, 2);
    assert_eq!(strict_json["ok"], false);
}

#[test]
fn 引数の誤りは1を返す() {
    let run = |argument: &str| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_documents-network"));
        command.args(["check", argument]).output().unwrap().status.code()
    };
    assert_eq!(run("--unknown"), Some(1));
    assert_eq!(run("--help"), Some(0));
}

#[test]
fn 読み込めなければ1を返す() {
    let path = directory("error", &[("documents.csv", "name,text\na,b\nc,d,e\n")]);
    let (code, json) = check(&path, &[]);
    std::fs::remove_dir_all(&path).unwrap();
    assert_eq!(code, 1);
    assert_eq!(json["ok"], false);
    assert!(json["error"].as_str().unwrap().contains("3行目"), "{json}");
    assert!(json["report"].is_null());
}
