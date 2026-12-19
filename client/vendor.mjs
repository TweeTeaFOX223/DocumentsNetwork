// package.json の依存パッケージから、画面で使うファイルだけを vendor/ へコピーする。
// ライブラリを更新するときだけ「npm install && npm run vendor」を実行する。
import { cpSync, mkdirSync, readdirSync, rmSync } from "node:fs";

const from = "node_modules";
const to = "vendor";
const fonts = "fomantic-ui-css/themes/default/assets/fonts";

rmSync(to, { recursive: true, force: true });
mkdirSync(`${to}/licenses`, { recursive: true });
for (const [source, target] of [
  ["jquery/dist/jquery.min.js", "jquery.min.js"],
  ["jszip/dist/jszip.min.js", "jszip.min.js"],
  ["mermaid/dist/mermaid.min.js", "mermaid.min.js"],
  ["fomantic-ui-css/semantic.min.css", "fomantic-ui-css/semantic.min.css"],
  ["jquery/LICENSE.txt", "licenses/jquery.txt"],
  ["jszip/LICENSE.markdown", "licenses/jszip.md"],
  ["mermaid/LICENSE", "licenses/mermaid.txt"],
  ["fomantic-ui-css/LICENSE.md", "licenses/fomantic-ui-css.md"],
]) {
  cpSync(`${from}/${source}`, `${to}/${target}`);
}
for (const file of readdirSync(`${from}/${fonts}`)) {
  if (/\.(woff2|txt)$/.test(file)) cpSync(`${from}/${fonts}/${file}`, `${to}/${fonts}/${file}`);
}
