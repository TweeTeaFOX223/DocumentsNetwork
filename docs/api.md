# 外部アプリ向けのAPI

[READMEに戻る](../README.md)

ほかのアプリから検索やグラフの計算を使うためのAPIです。`http://localhost:3000/api/v1` の下にあります。

このアプリは、手法を検証するための実験用ツールです。APIは、ほかのプログラムから実験データを登録し、検索や図の結果を集める用途を想定しています。運用中のシステムから常時呼び出す用途は想定しておらず、次の制限があります。

- 検索には認証がありません。
- 登録したデータの一部だけを追加・更新・削除することはできません。変更するときは、全件を登録し直します。
- 文書の `id` はデータ内の順番なので、登録し直すと変わることがあります。文書を特定するには、`name` に重複しない名前を付けてください。
- 手法や既定値の変更によって、同じ文章でも順位や類似度が変わることがあります。結果を記録するときは、使ったコミットと、指定した設定も残してください。

| メソッドとパス          | 内容                                                                     |
| ----------------------- | ------------------------------------------------------------------------ |
| `POST /search`          | 文章に似ている文書を、順位・類似度・似ている理由の単語とともに返す       |
| `POST /graph`           | 検索結果に、ネットワーク図の座標とエッジを加えて返す                     |
| `GET /health`           | 稼働確認。検索できる状態になると、バージョン、文書数、使える検索方法（`rankings`）を返す |
| `GET`・`PUT`・`DELETE /collections` | 検索対象のデータの登録と管理。[データの登録](#データの登録コレクション)を参照 |
| `GET /openapi.json`     | 仕様書（OpenAPI 3.1）。項目の説明やクライアントの自動生成に使える        |

アプリを別のアプリから起動する場合は、`--no-open` を付けて起動し、`GET /health` が応答するまで待ってください。

## リクエスト
必須なのは `text` だけです。ほかの項目を省略すると、画面の推奨と同じ手法になります。

| フィールド名  | 型      | 既定値  | 説明                                                         |
| ------------- | ------- | ------- | ------------------------------------------------------------ |
| `text`        | string  | （必須） | 検索する文章。単語への分割はサーバーが行う                   |
| `limit`       | number  | `100`   | 返す文書数の上限（1〜1000）。クエリ文書は数えない            |
| `includeText` | boolean | `false` | 文書の本文を応答に含める                                     |
| `layout`      | string  | `"KK"`  | `/graph` だけ。配置方法（`SE` / `MDS` / `CE` / `KK` / `KKCE` / `SGD` / `TFDP`）。`KKCE`、`SGD`（ストレス最小化法）、`TFDP`（t-FDP）は論文外 |
| `graph`       | string  | `"KNN"` | `/graph` だけ。グラフの種類（`KNN` / `MST` / `HML` / `MKNN`）。`MKNN` は論文外 |
| `seed`        | number  | なし    | `/graph` だけ。初期配置の乱数の種。同じ値なら同じ配置になる  |
| `removeOverlaps` | boolean | `false` | `/graph` だけ。配置後にノードの重なりを取り除く（論文外）。半径はクエリ文書を12、ほかを6とする |
| `keepAspect` | boolean | `false` | `/graph` だけ。配置の縦横比を保って描画領域に収める（論文外） |
| `stableLayout` | boolean | `false` | `/graph` だけ。似た条件の図が似た形になるようにする（論文外）。`true` で `seed` を省略すると、種は1になる |
| `distinctKeywords` | boolean | `false` | 1つの説明語に偏らないように、検索結果全体の説明語をまとめて選ぶ（論文外）。順位と類似度は変わらない |
| `blendSimilarity` | boolean | `false` | `/graph` だけ。線を結ぶときに、類似貢献度の類似度と通常の類似度の平均を使う（論文外）。`edges` の `similarity` もこの値になる。順位と説明語は変わらない |
| `weightedEdges` | boolean | `false` | `/graph` だけ。似ている文書を結ぶ線ほど短くする（論文外）。`layout` が `KK` か `KKCE` のときだけ使い、ほかの配置方法では無視する。`edges`、順位、説明語は変わらない |
| `ranking`     | string  | `"TFIDF"` | 検索方法（`TFIDF` / `BM25` / `HYBRID`）。`BM25` と `HYBRID` は論文外。`HYBRID` は `--embedding` を付けて起動したときだけ使える |
| `splitTopics` | boolean | `false` | 文章を話題に分け、話題ごとの検索結果を1件ずつ交互に並べる（論文外）。話題の数は自動で決まる。コレクションで最初に使うときは、準備に1秒ほどかかることがある |
| `weights`     | object  | `{}`    | 単語の重みの倍率（論文外）。`{"カメラ": 3, "価格": 0}` のように、単語ごとに0〜10で指定する（100語まで）。`0` の単語は検索に使わない |
| `collection`  | string  | `"default"` | 検索対象のコレクション（[データの登録](#データの登録コレクション)） |

画面の検索件数は、クエリ文書も1件と数えます。画面の「100件」と同じグラフにするには、`limit` を `99` にしてください。

## `/search` の応答
```json
{
  "query": {
    "keyword": "スマート",
    "contributions": [{ "word": "スマート", "share": 0.45 }]
  },
  "results": [
    {
      "id": 1234,
      "rank": 1,
      "name": "it-life-hack-0000000.txt",
      "similarity": 0.312,
      "keyword": "スマート",
      "contributions": [{ "word": "スマート", "share": 0.62 }]
    }
  ]
}
```
- `id`：データ内の順番（1から始まる）。3ファイル形式では `doc.txt` の行番号です。画面用のAPIの `id`（順番 + 1）とは異なります。
- `contributions`：類似度への貢献が大きい単語（最大5語）。`share` は類似度に占める割合（0〜1）です。説明語が上位5語に入らない場合は、5番目の代わりに説明語を入れます。
- 似ている文書がなければ、`results` は空の配列になります。
- `splitTopics` が `true` のときだけ、応答に `topics`（話題の配列。`text` は元の文章のうちその話題の範囲、`words` は内容を表す最大3語）が、`results` の各要素に `topic`（その文書を見つけた話題の番号。1から始まる）が加わります。このときの `similarity`、`keyword`、`contributions` は、その話題の範囲だけで計算した値です。

`/graph` の応答は、`query` と `results` の各要素に座標 `x`、`y` が加わります。ほかに `edges`（`source` と `target` は文書の `id` で、`0` はクエリ文書）、座標の範囲 `width` と `height`、使用した `layout`、`graph`、`seed` があります。

## データの登録（コレクション）
検索対象のデータを、APIで名前を付けて登録できます。登録したデータを「コレクション」と呼びます。起動時に `--data` から読み込んだデータは `default` という名前のコレクションで、APIでは変更できません。

| メソッドとパス                 | 内容                                                                 |
| ------------------------------ | -------------------------------------------------------------------- |
| `GET /collections`             | コレクションの一覧（名前、文書数、単語の種類、変更できるか、メモリにあるか、警告の数） |
| `GET /collections/{name}`      | 概要と、[読み込み時の検証](data.md#読み込み時の検証)と同じ検証の結果（登録したときのもの） |
| `PUT /collections/{name}`      | 登録する。同じ名前があれば置き換える（新規は201、置き換えは200）       |
| `DELETE /collections/{name}`   | 削除する（204）                                                      |

- 登録したデータは、保存先のフォルダに `<名前>/documents.csv`（[CSV形式](data.md#csv形式)、BOM付きUTF-8）と `<名前>/report.json`（検証の結果）として保存し、次に起動したときにも使えます。保存先は、既定では `--data` のフォルダと同じ場所の `0_collections`（このリポジトリでは `/0_collections`）で、`.gitignore` でGitの管理から外しています。`--store` で変更できます。
- 保存した `documents.csv` は、`--data 0_collections/<名前>` で起動したり、`check` コマンドで検証したりできます。
- `search` と `graph` に `"collection": "<名前>"` を付けると、そのコレクションを検索します。省略すると `default` を検索します。文書の `id` は、コレクション内の順番（1から）です。
- 研究用の画面では、画面右上の「データ」で検索対象を切り替えられます。切り替えると、URLに `?collection=<名前>` が付きます。地図は、研究用の画面で選んだ検索対象を引き継ぎます（地図の画面では切り替えられません）。
- 名前は、英小文字・数字・`-`・`_` の64文字以内で、英小文字か数字で始めます（フォルダ名に使うため）。
- 登録は、検証と索引の作成が終わってから応答します。7,368件（25MB）のCSVで約0.8秒でした。処理中の検索は古いデータで続き、応答の後の検索から新しいデータを使います。地図は、次に開いたときに計算し直します。
- リクエストの上限は、登録だけ64MBです（ほかのAPIは8MB）。これを超えるデータは、保存先に `<名前>/documents.csv` を直接置いて起動し直すと使えます。

### メモリの使い方
登録したコレクションは、使われたときにメモリに読み込みます。

- 起動時は、各コレクションの `report.json`（文書数や警告）だけを読みます。一覧、`GET /collections/{name}`、画面の「データ」は、文書を読み込まずに答えます。
- `search`、`graph`、画面での検索、地図でコレクションを使うと、メモリになければ `documents.csv` から読み込みます。読み込みの時間だけ、最初の応答が遅くなります。同時に同じコレクションを求められても、読み込みは1回です。別々のコレクションを同時に求められたときは、メモリを使いすぎないように1つずつ読み込みます。
- メモリに置くのは、最大 `--max-loaded` 個（既定は2）です。超えたら、最も長く使われていないものを外します。外したコレクションを検索中の要求は、そのまま最後まで続きます。`--data` から読み込んだ `default` は、常にメモリに置きます。
- 登録・置き換えたコレクションは、そのままメモリに置きます（使ったものとして数えます）。
- `report.json` がない（`documents.csv` を手で置いた）か、`documents.csv` の大きさか更新日時が `report.json` を作ったときと違う場合は、起動時に一度読み込んで作り直します。起動した後に `documents.csv` を書き換えた場合は、次にメモリへ読み込んだときに、データと概要の両方に反映します。登録したときに `report.json` だけを書けなかった場合も、登録は成功とし、次の起動時に作り直します。
- 保存した `documents.csv` を読み込めなくなっていた場合、そのコレクションを使う要求は500（`internal`）になり、理由を `detail` に書きます。

短い投稿（平均51文字）100万件のコレクションを2つ置いて測った結果です（Windows 11、リリースビルド）。

| 場面 | `--max-loaded 1` | `--max-loaded 2` |
| ---- | ---------------- | ---------------- |
| 起動（`report.json` あり） | 0.7秒、106MB | 同じ |
| 読み込んでいないコレクションの最初の検索 | 7〜9秒 | 7秒 |
| 読み込み済みのコレクションの検索 | 0.5秒 | 0.5秒 |
| 2つを交互に使ったときのメモリ | 約1.1GB（使うたびに読み込み直す） | 約1.8GB |

送る形式は、JSONかCSVです。

```bash
# JSON（name と category は省略可。省略した name は「3件目」のように順番になる）
curl -X PUT http://localhost:3000/api/v1/collections/news \
  -H "Content-Type: application/json" --data-binary @news.json

# CSV（1行目は見出し。CSV形式のファイルと同じ規則）
curl -X PUT http://localhost:3000/api/v1/collections/news \
  -H "Content-Type: text/csv" --data-binary @news.csv
```

```json
{
  "documents": [
    { "name": "野球の試合.txt", "text": "昨日の試合は延長戦になった。", "category": "スポーツ" },
    { "name": "カレーの作り方.txt", "text": "玉ねぎを炒め、スパイスを加える。", "category": "料理" }
  ]
}
```

登録の応答には、検証の結果（`report`）が入ります。文書が0件の場合や、CSVの値の数が見出しと合わない場合などは、`422`（`invalid_data`）で登録しません。警告があっても登録します。

**登録と削除を許可する相手**：`--write-token` を指定しないで起動すると、サーバーと同じPCからのリクエストだけを受け付けます。ほかのPCから登録・削除する場合は、起動時に `--write-token <トークン>`（または環境変数 `DOCUMENTS_NETWORK_WRITE_TOKEN`）を指定し、リクエストに `Authorization: Bearer <トークン>` を付けてください。トークンを指定すると、同じPCからの登録・削除にも必要になります。Dockerで起動した場合は、同じPCからでもコンテナの外からの接続になるため、トークンが必要です。

同じPCで動くリバースプロキシを通して公開する場合は、必ず `--write-token` を指定してください。ほかのPCからの接続もサーバーと同じPCからに見えるため、指定しないと誰でも登録・削除できます。

ブラウザで動く別のサイトからは、`--allow-origin` で許可していても登録・削除はできません（CORSでPUTとDELETEを許可していないため）。

## エラー
[RFC 9457](https://www.rfc-editor.org/rfc/rfc9457.html) の形式（`application/problem+json`）で返します。処理を分けるときは `code` を使ってください。
```json
{
  "type": "about:blank",
  "title": "Unprocessable Entity",
  "status": 422,
  "detail": "limitは1から1000までにしてください: 5000",
  "code": "invalid_parameter"
}
```

| ステータス | `code`                   | 原因                                                         |
| ---------- | ------------------------ | ------------------------------------------------------------ |
| 400        | `invalid_json`           | JSONとして読み取れない。UTF-8以外の文字コードで送った場合も含む |
| 403        | `host_not_allowed`       | 許可していないホスト名でアクセスした                         |
| 403        | `write_not_allowed`      | 登録・削除を許可していない（トークンがないか誤っている、または `--write-token` なしで起動したサーバーにほかのPCから送った） |
| 404        | `not_found`              | URLが誤っている                                              |
| 404        | `collection_not_found`   | 指定したコレクションがない                                   |
| 405        | `method_not_allowed`     | そのURLでは使えないメソッドを使った（使えるメソッドは `Allow` ヘッダーで分かる） |
| 409        | `read_only_collection`   | `default` を登録・削除しようとした                           |
| 413        | `payload_too_large`      | リクエストが8MB（登録は64MB）を超えている                    |
| 415        | `unsupported_media_type` | `Content-Type` が `application/json` ではない（登録は `application/json` か `text/csv`） |
| 422        | `invalid_parameter`      | 項目の不足、項目名の誤り、値の型や範囲の誤り、コレクションの名前の誤り |
| 422        | `invalid_data`           | 登録するデータに、検索できない誤りがある（文書が0件、CSVの値の数が合わないなど） |
| 422        | `no_similar_documents`   | `/graph` で、似ている文書が見つからなかった                  |
| 500        | `internal`               | サーバー内部の誤り                                           |

## 使用例
Python（追加のライブラリは不要）
```python
import json
import urllib.request

body = json.dumps({"text": "新しいスマートフォンが発売された", "limit": 5}).encode()
request = urllib.request.Request(
    "http://localhost:3000/api/v1/search", body, {"Content-Type": "application/json"}
)
with urllib.request.urlopen(request) as response:
    for item in json.load(response)["results"]:
        print(item["rank"], item["name"], round(item["similarity"], 3), item["keyword"])
```

PowerShell
```powershell
$body = @{ text = '新しいスマートフォンが発売された'; limit = 5 } | ConvertTo-Json
$response = Invoke-RestMethod http://localhost:3000/api/v1/search -Method Post `
    -ContentType 'application/json' -Body ([Text.Encoding]::UTF8.GetBytes($body))
$response.results | Format-Table rank, name, similarity, keyword
```

JavaScript（Node.js、または `--allow-origin` で許可したサイト）
```javascript
const response = await fetch("http://localhost:3000/api/v1/graph", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ text: "新しいスマートフォンが発売された", limit: 50, seed: 1 })
});
const { query, results, edges } = await response.json();
console.log(query.x, query.y, results.length, edges.length);
```

curl（日本語はUTF-8のファイルに保存して送る）
```bash
curl http://localhost:3000/api/v1/search -H "Content-Type: application/json" --data-binary @request.json
```
Windowsのcurlでは、コマンドに直接書いた日本語がUTF-8で送られず、400のエラーになることがあります。

## 利用時の注意
- 検索には認証がありません。標準では同じPCからだけ接続できます。`--host 0.0.0.0` やDockerで起動すると、ネットワーク内のほかのPCからも文書を検索できます。登録したコレクションも検索できるため、公開したくないデータは登録しないでください。
- ブラウザで動く別のサイトからは、`--allow-origin` で許可した場合だけ呼び出せます。
- 画面用の `/api/graph` と `/api/wakachi` は、画面に合わせて変更することがあります。外部アプリからは `/api/v1` を使ってください。
- 地図の画面用に、`GET /api/map?layout=TFDP`（`layout` は `TFDP`・`SGD`・`PMDS`、省略時は `TFDP`）と `GET /api/map/documents/{id}`（`id` は1始まり）、研究用の画面の「データ」に表示する `GET /api/dataset`（読み込んだデータの概要と、検証の警告）、`GET /api/samples`（`--samples` で取得しているデータの状態）もあります。`/api/samples` 以外は、`?collection=<名前>` でコレクションを指定できます。こちらも画面に合わせて変更することがあります。
