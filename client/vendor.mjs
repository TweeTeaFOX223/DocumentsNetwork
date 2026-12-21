// package.json の依存パッケージから、画面で使うファイルだけを vendor/ へコピーする。
// ライブラリを更新するときだけ「npm install && npm run vendor」を実行する。
import { cpSync, mkdirSync, rmSync } from "node:fs";

const from = "node_modules";
const to = "vendor";

rmSync(to, { recursive: true, force: true });
for (const directory of ["lato", "licenses"]) mkdirSync(`${to}/${directory}`, { recursive: true });
for (const [source, target] of [
  ["jszip/dist/jszip.min.js", "jszip.min.js"],
  ["mermaid/dist/mermaid.min.js", "mermaid.min.js"],
  ["@fontsource/lato/files/lato-latin-400-normal.woff2", "lato/lato-latin-400-normal.woff2"],
  ["@fontsource/lato/files/lato-latin-700-normal.woff2", "lato/lato-latin-700-normal.woff2"],
  ["jszip/LICENSE.markdown", "licenses/jszip.md"],
  ["mermaid/LICENSE", "licenses/mermaid.txt"],
  ["@fontsource/lato/LICENSE", "licenses/lato.txt"],
]) {
  cpSync(`${from}/${source}`, `${to}/${target}`);
}
