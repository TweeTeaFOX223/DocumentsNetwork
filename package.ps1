#Requires -Version 7
# 配布用のzipを dist/ に作る。GitHub Actionsからも使う。
# 実行ファイル、検索対象のデータ、クエリのサンプル、ライセンス表記をまとめる。
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
Set-Location $PSScriptRoot

$name = 'DocumentsNetwork-windows-x64'
$package = "dist/$name"
if (Test-Path dist) { Remove-Item dist -Recurse -Force }
$licenses = (New-Item "$package/licenses" -ItemType Directory -Force).FullName

# .cargo/config.toml の静的リンクの設定が効くように、app フォルダで実行する
Push-Location app
cargo build --release --locked
$metadata = cargo metadata --format-version 1 --locked --filter-platform x86_64-pc-windows-msvc |
    ConvertFrom-Json
Pop-Location

Copy-Item app/target/release/documents-network.exe, LICENSE $package
Copy-Item 0_data, 0_query $package -Recurse

# 実行ファイルに含まれるライブラリと辞書のライセンス
Copy-Item client/vendor/licenses "$licenses/web" -Recurse
Copy-Item client/vendor/fomantic-ui-css/themes/default/assets/fonts/LICENSE_*.txt "$licenses/web"
$used = $metadata.resolve.nodes.id
$crates = $metadata.packages | Where-Object { $_.source -and $_.id -in $used } | Sort-Object name, version
foreach ($crate in $crates) {
    $files = Get-ChildItem (Split-Path $crate.manifest_path) -File |
        Where-Object Name -Match '^(licen[sc]e|copying|copyright|notice|unlicense)'
    if ($files) {
        $target = New-Item "$licenses/rust/$($crate.name)-$($crate.version)" -ItemType Directory -Force
        $files | Copy-Item -Destination $target
    }
}
$crates | ForEach-Object { "$($_.name) $($_.version)`t$($_.license)`t$($_.repository)" } |
    Set-Content "$licenses/rust/index.txt"

# crateにライセンスの本文が入っていないもの
Copy-Item app/licenses/* "$licenses/rust"

# 内蔵辞書のライセンス表記は配布の条件なので、欠けていれば失敗させる
if (-not (Test-Path "$licenses/rust/lindera-ipadic-*/NOTICE.txt")) {
    throw '内蔵辞書(IPADIC)のライセンス表記が見つかりません。'
}

Compress-Archive $package "dist/$name.zip"
Get-Item "dist/$name.zip" | Select-Object Name, Length
