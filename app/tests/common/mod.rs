//! テストで使う小さなデータ。

use documents_network::dataset::Dataset;
use documents_network::search::Index;
use documents_network::server::App;
use documents_network::tokenizer::Tokenizer;

pub fn app() -> App {
    let animals = ["犬", "猫", "馬", "牛", "鳥"];
    let verbs = ["走る", "鳴く", "眠る", "食べる"];
    let texts: Vec<String> = animals
        .iter()
        .flat_map(|a| verbs.iter().map(move |v| format!("{a} が 公園 で {v}")))
        .chain((0..20).map(|i| format!("smart phone の 記事 {i}")))
        .collect();
    App {
        dataset: Dataset {
            names: (0..texts.len()).map(|i| format!("文書 {i}.txt")).collect(),
            index: Index::new(texts.iter().map(String::as_str)),
            texts,
            categories: None,
            generated: false,
            report: Default::default(),
        },
        tokenizer: Tokenizer::new().unwrap(),
        seed: None,
        map: Default::default(),
    }
}
