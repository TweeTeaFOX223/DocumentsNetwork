// 検索条件の取得と、URLへの保存
import { fetchDocument } from "./api.js";
import { boostedWeight, connectionErrorMessage, springVisuals, typedQueryName } from "./constants.js";
import { setGenerationStatus, updateFormState } from "./generation.js";
import { loadQuery, submitQuery } from "./query.js";
import { store } from "./store.js";

/** 入と切の設定。idは入力欄、paramとonはURLでの名前と値。ページに入力欄がない設定は、切とみなす */
const toggles = [
    { key: "removeOverlaps", id: "remove-overlaps", param: "overlap", on: "remove" },
    { key: "keepAspect", id: "keep-aspect", param: "aspect", on: "keep" },
    { key: "stableLayout", id: "stable-layout", param: "shape", on: "stable" },
    { key: "distinctKeywords", id: "distinct-keywords", param: "keyword", on: "distinct" },
    { key: "blendSimilarity", id: "blend-similarity", param: "link", on: "blend" },
    { key: "weightedEdges", id: "weighted-edges", param: "length", on: "similarity" },
    { key: "splitTopics", id: "split-topics", param: "topic", on: "split" }
];
const getToggle = ({ id }) => /** @type {HTMLInputElement | null} */ (document.getElementById(id));

/* このページで選べる、入と切の設定かどうか */
export function isToggleOffered(key)
{
    return getToggle(toggles.find((toggle) => toggle.key === key)) !== null;
}

/* 選んでいる値を返す関数。ページに選択肢がないときは、決まった値を返す */
function getRadioValue(name, fallback)
{
    const radio = /** @type {HTMLInputElement | null} */ (document.querySelector(`input[name="${name}"]:checked`));
    return radio?.value ?? fallback;
}

const getRankingSelect = () => /** @type {HTMLSelectElement | null} */ (document.querySelector("#ranking"));

// URLに文章を残す長さの上限(文字数)。日本語は1文字がURLの9文字になる
export const maxUrlTextLength = 1000;

/* 画面で選んでいる条件を返す関数 */
export function getNetworkOption(query)
{
    const visual = getRadioValue("visual", "KK");
    const checked = Object.fromEntries(toggles.map((toggle) => [toggle.key, getToggle(toggle)?.checked ?? false]));
    return {
        visual,
        graph  : getRadioValue("graph", "KNN"),
        search : getRadioValue("num-k", "100"),
        removeOverlaps: checked.removeOverlaps,
        keepAspect: checked.keepAspect,
        stableLayout: checked.stableLayout,
        distinctKeywords: checked.distinctKeywords,
        blendSimilarity: checked.blendSimilarity,
        weightedEdges: springVisuals.includes(visual) && checked.weightedEdges,
        splitTopics: checked.splitTopics,
        ranking: getRankingSelect()?.value ?? "TFIDF",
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
    const isAvailable = rankings.includes("HYBRID");
    for (const id of ["ranking", "trial-ranking"]) {
        const option = /** @type {HTMLOptionElement | null} */ (document.querySelector(`#${id} option[value="HYBRID"]`));
        if (option) option.disabled = !isAvailable;
    }
    const note = document.querySelector("#ranking-note");
    if (!note) return;
    note.textContent = isAvailable ? "" : "「BM25＋意味」は、起動時に --embedding でモデルを指定すると使えます。";
    note.hidden = isAvailable;
}

/* 検索条件をURLの#以降に残す関数。#以降はサーバーに送られない。文章もURLに入れたらtrueを返す */
export function saveConditionsToUrl(query, option, isRestoring)
{
    const params = new URLSearchParams({ visual: option.visual, graph: option.graph, num: option.search });
    toggles.forEach(({ key, param, on }) => {
        if (option[key]) params.set(param, on);
    });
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
        toggles.forEach((toggle) => {
            const input = getToggle(toggle);
            if (input) input.checked = params.get(toggle.param) === toggle.on;
        });
        const select = getRankingSelect();
        if (select) {
            const options = [...select.options];
            const option = options.find(({ value }) => value === (params.get("ranking") ?? "TFIDF"));
            select.value = (option ?? options.find(({ defaultSelected }) => defaultSelected)).value;
        }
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
    // 単語の重みを変えられないページでは、URLに重みがあっても使わない
    if (document.querySelector("#word-weights")) {
        params.getAll("exclude").forEach((word) => store.wordWeights.set(word, 0));
        params.getAll("boost").forEach((word) => store.wordWeights.set(word, boostedWeight));
    }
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
