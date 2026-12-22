# 起動方法とオプション

[READMEに戻る](../README.md)

画面の配信、分かち書き、検索、グラフ生成を1つの実行ファイルで行います。WindowsではDockerを使わずに動作します。MeCab、Node.js、Apache、gccのインストールも不要です。

| 起動方法 | 必要なもの | 向いている場合 |
| -------- | ---------- | -------------- |
| [start.batで起動する](#windowsで起動する) | Rust、Visual Studio C++ Build Tools | Windowsで、ソースコードから動かす場合 |
| [ビルド済みのzipを使う](#ビルド済みのzipを使うwindows) | なし | Windowsで、ビルドせずに使う場合 |
| [Dockerを使う](#dockerを使う) | Docker | WindowsにRustを入れたくない場合や、Windows以外で動かす場合 |

## Windowsで起動する

1. [Rust](https://rustup.rs/)（1.89以上）をインストールします。Windowsでは、Rustのインストール時に案内される「Visual Studio C++ Build Tools」も必要です。
2. このリポジトリをクローンします。URLは、リポジトリのページの「Code」ボタンで確認できます。

   ```
   git clone <このリポジトリのURL>
   cd DocumentsNetwork
   ```
3. `start.bat` をダブルクリックします。初回は数分かけてビルドし、2回目以降はすぐに起動します。起動するとブラウザが自動で開きます。開かない場合は `http://localhost:3000/` を開いてください。

コマンドで起動する場合は以下です。
```
cd app
cargo run --release -- --data ../0_data
```

`start.bat` は `--samples` を付けて起動し、[4つの公開データ](data.md#自動で取得する公開データ)を最初の1回だけダウンロードします。コマンド、zip、Dockerで起動する場合は、`--samples` を付けたときだけダウンロードします。

`start.bat` の後ろに付けたオプションも、そのままアプリに渡します（例：`start.bat --port 8080`）。

## ビルド済みのzipを使う（Windows）

このリポジトリのReleases にzipがあれば、ダウンロードして展開し、`documents-network.exe` をダブルクリックするだけで使えます。Rustのインストールは不要です。検索対象を変えるときは、展開先の `0_data` の中身を差し替えてください（[データの形式](data.md)）。

zipの作り方は次のとおりです。実行ファイル、`0_data`、`0_query`、ライセンス表記が入ります。
- GitHub：`v1.0.0` のような `v` で始まるタグをpushすると、テスト後にzipを作成し、Releasesに公開します。`main` へのpushとPull Requestでも、Actionsの実行結果からzipを取得できます。
- 手元：PowerShell 7で `./package.ps1` を実行すると、`dist` フォルダに作成します。

ビルド済みの実行ファイルを使うPCには、何もインストールする必要はありません。

## Dockerを使う

```
docker compose up --build
```
オプションを付ける場合は、`docker-compose.yaml` の `app` に `command: ["--allow-host", "my-pc"]` のように書きます。APIで登録したデータは、ホストの `0_collections` に保存します。コンテナの外から登録するには、`--write-token` が必要です。

以前の3コンテナ構成を使っていた場合は、`--remove-orphans` を付けると古いコンテナを削除できます。

## 起動オプション

| オプション          | 説明                                                                                   |
| ------------------- | -------------------------------------------------------------------------------------- |
| `--data <フォルダかCSV>` | 検索対象のデータの場所（データを置いたフォルダか、CSV形式の `.csv` ファイル）。省略時は、現在のフォルダ、実行ファイルの隣の順に `0_data` を探す |
| `--port <番号>`     | ポート番号（既定値: 3000）                                                             |
| `--host <アドレス>` | 待ち受けるアドレス（既定値: `127.0.0.1`）。ほかのPCから使う場合は `0.0.0.0`              |
| `--seed <整数>`     | 初期配置の乱数の種。指定すると毎回同じ配置になる                                       |
| `--samples`         | 公開されている4つのデータを、起動後に配布元からダウンロードし、検索対象に加える。登録済みならダウンロードしない（[自動で取得する公開データ](data.md#自動で取得する公開データ)） |
| `--no-open`         | 起動時にブラウザを開かない                                                             |
| `--allow-host <名前>` | URLのホスト名として許可する名前（例: `my-pc`）。`localhost` とIPアドレスは指定しなくても使える |
| `--allow-origin <URL>` | [外部アプリ向けのAPI](api.md)を、ブラウザから呼び出せるようにするサイト（例: `https://example.com`） |
| `--store <フォルダ>` | APIで登録したデータの保存先。省略時は `--data` のフォルダと同じ場所の `0_collections`。`--data 0_collections/<名前>` のように保存先の中のデータを指定したときは、その `0_collections`（[データの登録](api.md#データの登録コレクション)） |
| `--write-token <トークン>` | APIでデータを登録・削除するときに必要なトークン。指定すると、同じPCからでも必要になる。環境変数 `DOCUMENTS_NETWORK_WRITE_TOKEN` でも指定できる。省略するか空にすると、同じPCからだけ、トークンなしで登録・削除できる |
| `--max-loaded <N>` | 同時にメモリに置く、APIで登録したデータの数（既定は2。`--data` のデータは数えない）。超えたら、最も長く使われていないものをメモリから外す（[メモリの使い方](api.md#メモリの使い方)） |
| `--embedding <フォルダ>` | 検索方法「BM25＋意味」（論文外）で使うモデルのフォルダ。省略すると、この検索方法は選べない（[意味のモデルの用意](#意味のモデルの用意)） |

`--allow-host` と `--allow-origin` は、複数ある場合は繰り返し指定します。

## ほかのPCから使う

`--host 0.0.0.0` を付けて起動すると、同じネットワークのほかのPCから開けます。検索には認証がないため、ほかのPCからも文書を検索できるようになります。

ほかのPCから `http://my-pc:3000/` のようなホスト名で開くと、「許可していないホスト名です」と表示されます。IPアドレスで開くか、`--allow-host my-pc` を付けて起動してください。悪意のあるサイトがブラウザ経由で文書を読み取る攻撃（DNSリバインディング）を防ぐための制限です。

## 意味のモデルの用意

検索方法「BM25＋意味」（論文外）を使う場合だけ必要です。

モデルは同梱していません。[hotchpotch/static-embedding-japanese](https://huggingface.co/hotchpotch/static-embedding-japanese)（MITライセンス）の `0_StaticEmbedding` フォルダから、次の2つのファイルをダウンロードし、同じフォルダに置いてください。

- `tokenizer.json`（約2MB）
- `model.safetensors`（約134MB）

```
cd app
cargo run --release -- --data ../0_data --embedding <2つのファイルを置いたフォルダ>
```

Dockerを使う場合は、`docker-compose.yaml` の `volumes` に `- ./<モデルのフォルダ>:/model:ro` を加え、`command: ["--embedding", "/model"]` を指定してください。

モデルは手元のPCで計算に使うだけで、文章を外部に送ることはありません。文書のベクトルは、この検索方法を最初に使ったときに計算します。20万件（1件60文字程度）のデータでは、最初の検索に0.28秒、2回目以降は0.04秒かかり、使用メモリは約230MBから約430MBに増えました。

## 変更を反映する操作

- `0_data`、`app/src` を変更した場合：アプリを終了し、起動し直す
- `client` の画面（HTML、`css`、`js`）を変更した場合：画面は実行ファイルに埋め込まれるため、起動し直す。`app` フォルダで `cargo run -- --data ../0_data`（`--release` なし）を使って起動すると、ブラウザの再読み込みだけで反映される
- 画面で使うライブラリを更新する場合：`client` フォルダで `npm install`、`npm run vendor` を実行する（Node.jsが必要）。使うファイルを `client/vendor` にコピーする
