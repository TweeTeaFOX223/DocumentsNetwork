// 検索条件の取得と、URLへの保存
import { fetchDocument } from "./api.js";
import { boostedWeight, connectionErrorMessage, rankingLabelMap, springVisuals, typedQueryName } from "./constants.js";
import { find } from "./dom.js";
import { setGenerationStatus, updateFormState } from "./generation.js";
import { loadQuery, submitQuery } from "./query.js";
import { store } from "./store.js";

// URLに文章を残す長さの上限(文字数)。日本語は1文字がURLの9文字になる
export const maxUrlTextLength = 1000;

/* 画面で選んでいる条件を返す関数 */
export function getNetworkOption(query)
{
    const visual = find('input[name="visual"]:checked', HTMLInputElement).value;
    return {
        visual,
        graph  : find('input[name="graph"]:checked', HTMLInputElement).value,
        search : find('input[name="num-k"]:checked', HTMLInputElement).value,
        removeOverlaps: find("#remove-overlaps", HTMLInputElement).checked,
        keepAspect: find("#keep-aspect", HTMLInputElement).checked,
        stableLayout: find("#stable-layout", HTMLInputElement).checked,
        distinctKeywords: find("#distinct-keywords", HTMLInputElement).checked,
        blendSimilarity: find("#blend-similarity", HTMLInputElement).checked,
        weightedEdges: springVisuals.includes(visual) && find("#weighted-edges", HTMLInputElement).checked,
        splitTopics: find("#split-topics", HTMLInputElement).checked,
        ranking: find("#ranking", HTMLSelectElement).value,
        weights: Object.fromEntries(store.wordWeights),
        // 検索対象の文書をクエリ文書にしたときは、その文書自身を結果から除く
        excludeDocument: query.documentId || null
    };
}

/* 使える検索方法をサーバーに確かめ、使えないものの理由を表示する関数 */
export async function renderRankings()
{
    let rankings;
    try {
        const response = await fetch("./api/v1/health");
        rankings = (await response.json()).rankings;
    } catch {
        return;
    }
    const note = document.querySelector("#ranking-note");
    const isAvailable = rankings.includes("HYBRID");
    for (const id of ["ranking", "trial-ranking"]) {
        find(`#${id} option[value="HYBRID"]`, HTMLOptionElement).disabled = !isAvailable;
    }
    note.textContent = isAvailable ? "" : "「BM25＋意味」は、起動時に --embedding でモデルを指定すると使えます。";
    note.hidden = isAvailable;
}

/* 検索条件をURLの#以降に残す関数。#以降はサーバーに送られない。文章もURLに入れたらtrueを返す */
export function saveConditionsToUrl(query, option, isRestoring)
{
    const params = new URLSearchParams({ visual: option.visual, graph: option.graph, num: option.search });
    if (option.removeOverlaps) params.set("overlap", "remove");
    if (option.keepAspect) params.set("aspect", "keep");
    if (option.stableLayout) params.set("shape", "stable");
    if (option.distinctKeywords) params.set("keyword", "distinct");
    if (option.blendSimilarity) params.set("link", "blend");
    if (option.weightedEdges) params.set("length", "similarity");
    if (option.splitTopics) params.set("topic", "split");
    if (option.ranking !== "TFIDF") params.set("ranking", option.ranking);
    Object.entries(option.weights).forEach(([word, weight]) => {
        params.append(weight === 0 ? "exclude" : "boost", word);
    });
    const isTextInUrl = Boolean(query.documentId) || query.text.length <= maxUrlTextLength;
    if (query.documentId) {
        // 検索対象の文書は、長くても番号だけで表せる
        params.set("doc", query.documentId);
    } else if (isTextInUrl) {
        if (query.name !== typedQueryName) params.set("name", query.name);
        params.set("text", query.text);
    }
    const hash = `#${params}`;
    const url = `${location.pathname}${location.search}${hash}`;
    // 長い文章も、同じタブでの再読み込みや「戻る」で戻せるように、履歴の項目に入れておく
    const state = { ...query, trail: store.queryTrail };
    const isSame = location.hash === hash && history.state?.text === query.text;
    try {
        if (isRestoring || isSame || !location.hash) history.replaceState(state, "", url);
        else history.pushState(state, "", url);
    } catch (error) {
        console.warn("検索条件をURLに残せませんでした:", error);
    }
    return isTextInUrl;
}

/* URLに残した検索条件を入力欄に戻し、文章があればグラフを生成する関数 */
export async function restoreConditionsFromUrl()
{
    const params = new URLSearchParams(location.hash.slice(1));
    [["visual", "visual"], ["graph", "graph"], ["num-k", "num"]].forEach(([inputName, key]) => {
        /** @type {NodeListOf<HTMLInputElement>} */
        const radios = document.querySelectorAll(`input[name="${inputName}"]`);
        const radio = [...radios].find((input) => input.value === params.get(key));
        if (radio) radio.checked = true;
    });
    if (params.has("visual")) {
        find("#remove-overlaps", HTMLInputElement).checked = params.get("overlap") === "remove";
        find("#keep-aspect", HTMLInputElement).checked = params.get("aspect") === "keep";
        find("#stable-layout", HTMLInputElement).checked = params.get("shape") === "stable";
        find("#distinct-keywords", HTMLInputElement).checked = params.get("keyword") === "distinct";
        find("#blend-similarity", HTMLInputElement).checked = params.get("link") === "blend";
        find("#weighted-edges", HTMLInputElement).checked = params.get("length") === "similarity";
        find("#split-topics", HTMLInputElement).checked = params.get("topic") === "split";
        const ranking = params.get("ranking");
        find("#ranking", HTMLSelectElement).value = Object.hasOwn(rankingLabelMap, ranking) ? ranking : "TFIDF";
    }
    updateFormState();

    const saved = params.size > 0 ? history.state : null;
    let query = null;
    if (params.has("text")) {
        query = { name: params.get("name") || typedQueryName, text: params.get("text") };
    } else if (saved?.text) {
        query = { name: saved.name, text: saved.text, documentId: saved.documentId };
    } else if (params.has("doc")) {
        query = await loadDocument(params.get("doc"));
    }
    if (!query?.text) return;
    loadQuery(query, Array.isArray(saved?.trail) ? saved.trail : []);
    params.getAll("exclude").forEach((word) => store.wordWeights.set(word, 0));
    params.getAll("boost").forEach((word) => store.wordWeights.set(word, boostedWeight));
    store.isRestoringConditions = true;
    submitQuery();
}

/* URLで指定された文書を、クエリ文書として返す関数 */
async function loadDocument(id)
{
    try {
        const query = await fetchDocument(id);
        if (query) return query;
        setGenerationStatus(`URLで指定された文書（${id}番）が見つかりません。`, true);
    } catch {
        setGenerationStatus(connectionErrorMessage, true);
    }
    return null;
}
