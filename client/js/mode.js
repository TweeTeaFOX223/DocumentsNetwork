// 画面のモード。全部入り(index.html)、元論文だけ(paper.html)、新規(new.html)の3つのページで、同じ部品を使う。
// 選べる設定は、それぞれのページのHTMLにある入力欄で決まる。ここでは、評価指標や実験の範囲の違いを決める
import { typedQueryName } from "./constants.js";
import { currentCollection } from "./store.js";

const paperMetrics = ["cv", "overlapPairs"];
const extraMetrics = ["intruders", "hiddenShare", "stress", "neighborhood", "crossings"];

/**
 * metricsは表示する評価指標、axesは散布図の横軸と縦軸、scopesは「全設定の実験」で選べる範囲
 * @type {Record<string, { metrics: string[], axes: string[], scopes: string[] }>}
 */
const modes = {
    full: { metrics: [...paperMetrics, ...extraMetrics], axes: paperMetrics, scopes: ["paper", "basic", "all"] },
    paper: { metrics: paperMetrics, axes: paperMetrics, scopes: ["paper"] },
    new: { metrics: extraMetrics, axes: ["intruders", "stress"], scopes: ["basic", "all"] }
};
export const modeName = document.body.dataset.mode;
export const mode = modes[modeName];

/* ほかのモードへのリンクに、検索対象と入力中の文章を引き継ぐ関数。設定は、移った先のモードの最初の値になる */
export function updateModeLinks({ name, text, documentId })
{
    const params = new URLSearchParams();
    if (documentId) {
        params.set("doc", String(documentId));
    } else if (text.trim()) {
        if (name !== typedQueryName) params.set("name", name);
        params.set("text", text);
    }
    const search = currentCollection ? `?collection=${encodeURIComponent(currentCollection)}` : "";
    const hash = params.size > 0 ? `#${params}` : "";
    document.querySelectorAll("#mode-links a").forEach((/** @type {HTMLAnchorElement} */ link) => {
        const isCurrent = link.dataset.mode === modeName;
        if (isCurrent) link.setAttribute("aria-current", "page");
        link.href = `${link.pathname}${search}${isCurrent ? "" : hash}`;
    });
}
