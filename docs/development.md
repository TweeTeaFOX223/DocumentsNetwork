# 開発者向け情報

[READMEに戻る](../README.md)

## 構成

| 場所                   | 内容                                                                   |
| ---------------------- | ---------------------------------------------------------------------- |
| `app/src/server.rs`    | 画面の配信と、画面用のAPI                                              |
| `app/src/api.rs`       | 外部アプリ向けのAPI                                                    |
| `app/src/tokenizer.rs` | 前処理と分かち書き                                                     |
| `app/src/dataset.rs`   | データの読み込み（フォルダ形式、CSV形式、3ファイル形式と文字コードの判定） |
| `app/src/validation.rs` | データの検証（警告）と、その表示                                     |
| `app/src/collection.rs` | APIで登録したデータ（コレクション）の管理と保存                      |
| `app/src/samples.rs`   | 公開データの自動取得（`--samples`）                                    |
| `app/src/latex.rs`     | 論文のLaTeXのソースから本文を取り出す処理                              |
| `app/src/search.rs`    | TF-IDFによる検索、類似貢献度ベクトルの計算、論文外の検索方法と単語の重み |
| `app/src/split.rs`     | 論文外の「話題ごとに分けて検索する」で使う、文章を話題に分ける計算     |
| `app/src/semantic.rs`  | 論文外の「BM25＋意味」で使う、単語の意味のベクトル                     |
| `app/src/graph.rs`     | グラフ構成法（`KNN` / `MST` / `HML`、論文外の `MKNN`）                 |
| `app/src/layout.rs`    | 可視化手法（`SE` / `MDS` / `CE` / `KK`、論文外の `KKCE` / `SGD` / `TFDP`）、論文外の重なりの除去、縦横比の保持、図の形の安定化、類似度に応じた線の長さ |
| `app/src/overview.rs`  | コーパス全体の地図（おまけ）。グラフの作成、配置、評価。`SGD` と `TFDP` の計算もここにある |
| `app/src/topics.rs`    | 地図の話題の自動分けと名前付け                                         |
| `app/src/trial.rs`     | 「追加の検討」タブ。多数のクエリを自動で作り、方法を比べる計算         |
| `app/src/study.rs`     | 「追加の検討」タブ。文書以外のグラフの読み込みと配置、共起ネットワークの作成 |
| `app/src/task.rs`      | 「人による比較」タブ。画面を使い比べるための問題と、その正解を作る処理 |
| `app/data/graphs.txt`  | 「追加の検討」タブで使う公開グラフと、作者が公開している配置の採点。出典とライセンスは `app/licenses/tsNET-graphs.txt` |
| `client/index.html`、`client/paper.html`、`client/new.html` | 検索結果の画面。順に、全部入り、元論文だけ、新規のモード。選べる設定とタブの構成は、それぞれのHTMLに書く |
| `client/parts`         | 3つのモードで共通の部品（HTML）。各ページの `<!-- include: parts/名前.html -->` の位置に、サーバーが差し込んで配信する |
| `client/map.html`      | コーパス全体の地図の画面                                               |
| `client/js`            | 画面のJavaScript（ESモジュール）。`main.js` が検索結果の画面（3つのモードで共通）、`map.js` が地図の入口。複数のモジュールで使う状態は `store.js` にまとめる。モードごとの評価指標と実験の範囲は `mode.js` にある。「手法の比較」タブは `compare.js`、「追加の検討」タブは `trial.js`（多数のクエリでの比較）と `study.js`（文書以外のグラフ）、「人による比較」タブは `usability.js`（進行と記録）と `usability-plan.js`（順番、採点、集計）にある |
| `client/css`           | 画面のCSS。色は `base.css` の変数で指定する                            |
| `client/vendor`        | 画面で使うライブラリ（Mermaid）とフォント（Lato）。Mermaidは、使うときに読み込む |
| `client/tests`         | 画面の操作テスト（Playwright）と、評価の計算のテスト                   |
| `package.ps1`          | 配布用zipの作成                                                        |
| `app/tests/golden`     | 元のC言語版から作成した正解データ。`cargo test --release` で比較する（`SE` を除く） |
| `docs`                 | 詳しい説明。READMEから参照する                                         |

<p align="center">
  <img alt="アプリのシーケンス図" src="../0_thesis/images/app_screen_sequence.png">
</p>

## テスト
サーバーと計算のテストは、`app` フォルダで実行します。
```
cargo test --release
```

画面のテストには、Node.jsが必要です。`client` フォルダで実行します。画面にビルドの工程はなく、Node.jsは型検査、テスト、ライブラリの更新だけに使います。
```
npm ci
npx playwright install --only-shell chromium
npm run check
npm test
```
- `npm run check`：TypeScriptで、JavaScriptの型を検査します。APIの応答などの型は `client/js/types.d.ts` にあります。
- `npm test`：アプリをポート3970で起動し、ブラウザで画面を操作して確かめます。登録したデータは `client/test-results` に保存するため、`0_collections` には影響しません。

GitHub Actionsでも、これらのテストを実行します。

## 画面用のグラフ生成API仕様
client からサーバーへ送るリクエストと、返却されるレスポンスの仕様です。分かち書きだけを行うAPI（`POST /api/wakachi`、`{"text": "文章"}` を送ると `{"wakachiSentence": "単語 単語"}` を返す）もあります。

### エンドポイント
- URL: `http://localhost:3000/api/graph`
- Method: `POST`
- Content-Type: `application/json`

### リクエストボディ（JSON）
| フィールド名  | 型     | 必須 | 説明                                             |
| ------------- | ------ | ---- | ------------------------------------------------ |
| `name`        | string | 必須 | クエリ文書名（例: `1 sample.txt`）。先頭の整数と空白は取り除かれる |
| `normalText`  | string | 必須 | クエリ文書の原文                                 |
| `wakachiText` | string | 任意 | 分かち書き済みテキスト。省略時は `normalText` から生成 |
| `networkType` | string | 必須 | 可視化アルゴリズム（`SE` / `MDS` / `CE` / `KK` / `KKCE` / `SGD` / `TFDP`）。`KKCE`、`SGD`（ストレス最小化法）、`TFDP`（t-FDP）は論文外 |
| `graphType`   | string | 必須 | グラフ構築アルゴリズム（`MST` / `KNN` / `HML` / `MKNN`）。`MKNN` は論文外 |
| `searchNum`   | string | 必須 | 検索文書数（`2`〜`1000`。画面では `50` / `100` / `150` / `200`） |
| `seed`        | number | 任意 | 初期配置の乱数の種                               |
| `removeOverlaps` | boolean | 任意 | 配置後にノードの重なりを取り除く（論文外）。省略時は `false` |
| `keepAspect` | boolean | 任意 | 配置の縦横比を保って描画領域に収める（論文外）。省略時は `false` |
| `stableLayout` | boolean | 任意 | 似た条件の図が似た形になるようにする（論文外）。省略時は `false` |
| `previous`    | array | 任意 | 前の図での文書の位置（`{document, x, y}` の配列、1000件まで）。`document` はデータ内の順番（1から始まる）で、検索対象にないクエリ文書は `0`。`stableLayout` が `true` のときだけ使い、同じ文書が近い位置に残るように配置する |
| `distinctKeywords` | boolean | 任意 | 1つの説明語に偏らないように、図全体の説明語をまとめて選ぶ（論文外）。省略時は `false` |
| `blendSimilarity` | boolean | 任意 | 線を結ぶときに、通常の類似度も使う（論文外）。省略時は `false` |
| `weightedEdges` | boolean | 任意 | 似ている文書を結ぶ線ほど短くする（論文外）。`networkType` が `KK` か `KKCE` のときだけ使い、ほかでは無視する。省略時は `false` |
| `splitTopics` | boolean | 任意 | `normalText` を話題に分け、話題ごとの検索結果を交互に並べる（論文外）。`wakachiText` は、クエリ文書自身の特徴だけに使う。省略時は `false` |
| `ranking`     | string | 任意 | 検索方法（`TFIDF` / `BM25` / `HYBRID`）。省略時は `TFIDF` |
| `weights`     | object | 任意 | 単語の重みの倍率（0〜10、100語まで）。省略時はすべて1 |
| `excludeDocument` | number | 任意 | 検索結果から除く文書の、データ内の順番（1から始まる。ノードの `id` − 1） |
| `collection`  | string | 任意 | 検索対象の[コレクション](api.md#データの登録コレクション)。省略時は `default` |

### レスポンスボディ（JSON）
| フィールド名 | 型    | 説明       |
| ------------ | ----- | ---------- |
| `edges`      | array | エッジ配列 |
| `nodes`      | array | ノード配列 |
| `seed`       | number | 使用した乱数の種。リクエストに指定すると同じ配置を再現できる |
| `topics`     | array | クエリ文書を分けた話題。`text` は元の文章のうちその話題の範囲、`words` は内容を表す最大3語。`splitTopics` のときだけ含む |
| `queryWords` | array | クエリ文書の単語（重みの大きい順に最大20語）。`word` は単語、`share` は重みを変える前の割合（0〜1） |

入力に問題がある場合は、ステータスコード400と `{"error": "理由"}` を返します。

`edges` 要素:
- `x1`, `y1`（number）： エッジの始点ノードの2D座標（ピクセル値）
- `x2`, `y2`（number）：エッジの終点ノードの2D座標（ピクセル値）
- `similarity`（number）：そのエッジで結ばれている2文書間のコサイン類似度。ノートブック等でエッジ長との相関確認や定量評価に利用可能
- `sourceId`（number）：始点ノードに対応する文書ID
- `sourceFileName`（string）：始点ノードに対応する文書ファイル名
- `targetId`（number）：終点ノードに対応する文書ID
- `targetFileName`（string）：終点ノードに対応する文書ファイル名

補足:
- `similarity` は「各ノード単体のスコア」ではなく、「そのエッジで結ばれている2文書の組」に対する値です。
- 例えば `edges[0]` がノードAとノードBを結ぶ線なら、`edges[0].similarity` は「文書Aと文書Bの類似度」です。
- 類似度は、各文書の類似貢献度ベクトルを正規化したうえで、その内積（コサイン類似度）として算出しています。
- そのため、値は「そのエッジがどれだけ内容的に近い文書同士を結んでいるか」を表します。
- 以前のC言語版は、この値を本来より小さく出力していました。C言語版で保存したログの `similarity` とは比較できません。座標やエッジのつながりには影響しません。
- `nodes` 配列の `title` は文書本文、`edges` は接続関係とその接続に対応する文書間類似度、という関係です。

`nodes` 要素:
- `category`（number）：説明語のカテゴリー番号（1以上）。同じ番号のノードは同じ説明語グループに属し、同色で描画される
- `keyword`（string）：そのノードの説明語（例：旅行、CM）。ノードがどのトピックで類似しているかを示す
- `rank`（number）：クエリ文書との類似度の順位。クエリ文書は0。`splitTopics` のときは、話題ごとの結果を交互に並べた順番
- `querySimilarity`（number）：クエリ文書とのコサイン類似度。`splitTopics` のときは、`topic` の範囲との類似度
- `topic`（number）：その文書を見つけた話題の番号（1から始まる）。`splitTopics` のときの、クエリ文書以外のノードだけにある
- `contributions`（array）：類似度への貢献が大きい単語（最大5語、大きい順）。説明語が上位5語に入らない場合は、5番目の代わりに説明語を入れる。`word` は単語、`share` は `querySimilarity` に占める割合（0〜1）
- `id`（number）：文書ID。クエリ文書は1、それ以外はデータ内の順番 + 1（3ファイル形式では uid.txt の行番号 + 1）
- `fileName`（string）：文書の名前（3ファイル形式では uid.txt に記載されたもの）
- `title`（string）：文書の本文テキスト。ホバー時の概要表示やクリック時の詳細表示に使用される
- `cx`, `cy`（number）：ノードの中心座標（ピクセル値）。描画領域（横1600px・縦700px）内に正規化済み
- `r`（number）：ノードの半径。クエリ文書（先頭ノード）は 12、それ以外は 6
- `color`（string, 例: `#E60012`）：ノードの塗り色（HEXカラーコード）。category の値に応じて動的に生成される

### 軽いリクエストサンプル
```bash
curl -X POST "http://localhost:3000/api/graph" \
  -H "Content-Type: application/json" \
  --data-raw '{"name":"1 sample.txt","normalText":"検索したい文章です。","wakachiText":"検索 したい 文章 です 。","networkType":"KK","graphType":"KNN","searchNum":"50"}'
```

### 軽いレスポンスサンプル
```json
{
  "edges": [
    {
      "x1": 231.51,
      "y1": 114.61,
      "x2": 390.91,
      "y2": 514.59,
      "similarity": 0.842531,
      "sourceId": 1,
      "sourceFileName": "sample.txt",
      "targetId": 12,
      "targetFileName": "sample-2.txt"
    }
  ],
  "nodes": [
    {
      "category": 1,
      "keyword": "サンプル",
      "rank": 0,
      "querySimilarity": 1.0,
      "contributions": [{ "word": "サンプル", "share": 0.75 }, { "word": "文章", "share": 0.25 }],
      "id": 1,
      "fileName": "sample.txt",
      "title": "本文の要約テキスト",
      "cx": 231.51,
      "cy": 114.61,
      "r": 12,
      "color": "#E60012"
    }
  ]
}
```

## 単語の集まり方のAPI
「手法の比較」タブで使います。検索方法は、常にTF-IDFです。

- URL: `http://localhost:3000/api/concentration`
- Method: `POST`
- Content-Type: `application/json`

| リクエスト | 型 | 必須 | 説明 |
| ---------- | -- | ---- | ---- |
| `normalText` | string | 必須 | クエリ文書の原文 |
| `searchNum` | string | 必須 | 検索文書数（`2`〜`1000`。クエリ文書も1件と数える） |
| `excludeDocument` | number | 任意 | 検索結果から除く文書の、データ内の順番（1から始まる） |
| `collection` | string | 任意 | 検索対象のコレクション。省略時は `default` |

| レスポンス | 型 | 説明 |
| ---------- | -- | ---- |
| `documents` | number | 計算に使った文書の数（クエリ文書を含む） |
| `proposed` | array | 類似貢献度の累積。先頭が上位1語、次が上位2語の合計で、最後は1になる |
| `baseline` | array | 比較法の累積。並びは `proposed` と同じ |
| `words` | array | 類似貢献度の平均が大きい単語（最大10語）。`word` は単語、`share` は平均の割合（0〜1） |

入力に問題がある場合の応答は、グラフ生成APIと同じです。

## 文書以外のグラフの配置API
「追加の検討」タブで使います。`GET /api/study` は、同梱のグラフの一覧を返します。

- URL: `http://localhost:3000/api/study`
- Method: `POST`
- Content-Type: `application/json`

| リクエスト | 型 | 必須 | 説明 |
| ---------- | -- | ---- | ---- |
| `layout` | string | 必須 | `KK`、`KKCE`、`CE`、`MDS`、`SE`、`SGD`（ストレス最小化法）、`TFDP`、`PMDS` |
| `sample` | string | 任意 | 同梱のグラフの名前。省略すると `edges` を使う |
| `edges` | string | 任意 | 線の一覧。1行に1本で、2つの点の名前をカンマ、タブ、空白のいずれかで区切る |
| `seed` | number | 任意 | 乱数の種（最初は1）。`SGD`、`TFDP`、`PMDS` では使わない |

応答の `nodes` と `edges` は、点と線の座標です。`dropped` は除いた点の数、`seconds` は計算時間です。

`POST /api/study/words` は、検索対象のデータから共起ネットワークを作ります。`collection`（省略時は `default`）と `seed` を送ると、`edges` に使える線の一覧を返します。

## 多数のクエリで方法を比べるAPI
「追加の検討」タブで使います。クエリは、検索対象の文書から `seed` で決まる順に選びます。`offset` を変えて少しずつ計算しても、まとめて計算した場合と同じ値になります。

- URL: `http://localhost:3000/api/trial`
- Method: `POST`
- Content-Type: `application/json`

| リクエスト | 型 | 必須 | 説明 |
| ---------- | -- | ---- | ---- |
| `kind` | string | 必須 | `reading`（読み方）、`split`（話題の分け方）、`layout`（配置方法）、`damage`（図を壊す）、`stability`（安定性）、`links`（線の結び方）、`keywords`（説明語）、`search`（検索方法）、`concentration`（類似貢献度の集中） |
| `count` | number | 必須 | クエリの数（1〜500） |
| `offset` | number | 任意 | 何番目のクエリから計算するか（最初は0） |
| `seed` | number | 任意 | 乱数の種（最初は1） |
| `collection` | string | 任意 | 検索対象のコレクション。省略時は `default` |
| `topics` | number | 任意 | `reading` で、1つのクエリにつなぐ文書の数（1〜3。最初は2） |
| `ranking` | string | 任意 | `keywords` で使う検索方法。`TFIDF`（最初の値）、`BM25`、`HYBRID` |
| `half` | boolean | 任意 | `search` で、冒頭の40文字の代わりに前半をクエリにする |

| 応答 | 型 | 説明 |
| ---- | -- | ---- |
| `rows` | array | 方法の名前 |
| `metrics` | array | 指標。`name`、小数点以下の桁数 `digits`、割合かどうか `isPercent`、大きいほど良いか `isHigh`（決めない場合は `null`）、正解の決め方 `judge`（`auto`、`category`、`null`） |
| `values` | array | クエリ、方法、指標の順に並ぶ値。測れない値は `null` |
| `base` | number | 比べる基準にする行（0から始まる）。なければ `null` |
| `contest` | number | 最も良い方法の割合を数える、先頭からの行の数。なければ `null` |
| `skipped` | number | 条件に合わず、測らなかったクエリの数 |
| `hasMore` | boolean | 使える文書が残っているかどうか |

## 画面を使い比べる問題のAPI
「人による比較」タブで使います。クエリにする文書は、検索対象の文書から `seed` で決まる順に選びます。同じ条件なら、同じ問題になります。

- URL: `http://localhost:3000/api/task`
- Method: `POST`
- Content-Type: `application/json`

| リクエスト | 型 | 必須 | 説明 |
| ---------- | -- | ---- | ---- |
| `kind` | string | 必須 | `topic`（見本と同じ話題の文書を選ぶ）、`reason`（最も多い理由の単語を選ぶ） |
| `seed` | number | 必須 | 乱数の種 |
| `count` | number | 必須 | 問題の数（1〜30） |
| `offset` | number | 任意 | 使わずに飛ばす問題の数（0〜100。最初は0） |
| `documents` | number | 必須 | 図に入れる文書の数（30〜200。クエリ文書も数える） |
| `collection` | string | 任意 | 検索対象のコレクション。省略時は `default` |

応答の `questions` は、問題の配列です。文書の番号は、クエリ文書を0とする、検索結果の順位です。

| 応答 | 型 | 説明 |
| ---- | -- | ---- |
| `nodes` | array | 文書。`document`（データ内の順番）、`text`、`keyword`、`contributions`、`similar`（最も似ている10件）、座標の `x`、`y`、`r` |
| `edges` | array | 線で結ぶ文書の組 |
| `legend` | array | 色を付ける説明語（最大7語、文字の順） |
| `sample` | number | 見本の文書。`reason` では `null` |
| `choices` | array | 選択肢の単語。`topic` では空 |
| `answers` | array | 正解の文書（`topic`）か、正解の選択肢の番号（`reason`） |

- `topic` では、同じ分類の文書が検索結果に5件以上あり、全体の4割以下である文書を見本にします。
- `reason` では、最も多い説明語が2番目の1.3倍以上あり、全体の半分以下である検索結果を使います。
- 条件に合う文書が足りない場合と、`topic` で分類のないデータを使った場合は、ステータスコード400と理由を返します。

## 入力サイズの制限
サーバーが受け付けるリクエストは8MBまでです。画面では、送信前に次の上限を確認しています。

| 対象                       | 上限         |
| -------------------------- | ------------ |
| `name`                     | 4095 bytes   |
| `normalText`               | 262143 bytes |
| `wakachiText` の各トークン | 511 bytes    |
