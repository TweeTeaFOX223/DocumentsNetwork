// グラフの生成の流れと、状態の表示
import { getNetworkOption, maxUrlTextLength, saveConditionsToUrl } from "./conditions.js";
import { boxNetworkId, graphLabelMap, graphWorkspaceId, rankingLabelMap, springVisuals, visualLabelMap } from "./constants.js";
import { createTextElement, find } from "./dom.js";
import { setLatestGraphInfo } from "./export.js";
import { clearGraph } from "./graph.js";
import { fitGraphHeight, setGraphWorkspaceLocked } from "./layout.js";
import { updateLogGeneration } from "./log.js";
import { updateModeLinks } from "./mode.js";
import { getQueryInput } from "./query.js";
import { createRequestPayload, generateNetWork, getWakachiSentence, validateUploadDocument } from "./request.js";
import { store } from "./store.js";

// 表示中のグラフの文章と設定。グラフがないときはnull
let shown = null;

// 「図の形を安定させる」で最後に生成した図。最初から計算した場合はpreviousが空になる
/** @type {{ key: string, previous: import("./types.js").PreviousNode[], positions: import("./types.js").PreviousNode[] } | null} */
let stableGraph = null;

/* 前の図での文書の位置を返す関数。同じ条件で生成し直すときは、同じ図になるように前回と同じ位置を使う */
function getPreviousPositions(key)
{
    if (!stableGraph) return [];
    return stableGraph.key === key ? stableGraph.previous : stableGraph.positions;
}

/* 応答の座標を、文書の番号と位置の組にする関数 */
function toPositions(nodes, option)
{
    return nodes.map(({ id, cx, cy }, index) => ({
        // 応答のidは、クエリ文書が1、検索対象の文書が「データ内の順番+1」
        document: index === 0 ? option.excludeDocument ?? 0 : id - 1,
        x: cx,
        y: cy
    }));
}

export function setGenerating(generating)
{
    store.isGenerating = generating;
    if (generating) shown = null;
    updateFormState();
    const button = find("#generate-button", HTMLButtonElement);
    button.disabled = generating;
    button.textContent = generating ? "生成中…" : "グラフを生成";
    const workspace = document.querySelector(graphWorkspaceId);
    workspace.classList.toggle("is-loading", generating);
    workspace.setAttribute("aria-busy", String(generating));
}

export function setGenerationStatus(text, isError = false)
{
    const status = document.querySelector("#generation-status");
    if (!status) return;
    status.textContent = text || "";
    status.classList.toggle("is-error", Boolean(isError));
}

/* 生成に失敗したときに、前のグラフを消して、ボタンの下とグラフの欄に理由を表示する関数 */
function showGenerationFailure(message)
{
    const text = `グラフを生成できませんでした。${message || "ログを確認してください。"}`;
    clearGraph();
    stableGraph = null;
    const box = createTextElement("p", "graph-failure", text);
    document.querySelector(boxNetworkId).append(box);
    fitGraphHeight();
    setGraphWorkspaceLocked(true);
    setGenerationStatus(text, true);
}

/* 設定の要約と、表示中のグラフから文章や設定を変えたことを表示する関数 */
export function updateFormState()
{
    const query = getQueryInput();
    const option = getNetworkOption(query);
    document.querySelector("#option-summary").textContent = [
        option.visual,
        option.graph,
        `${option.search}件`,
        ...(option.ranking === "TFIDF" ? [] : [rankingLabelMap[option.ranking]]),
        ...(option.splitTopics ? ["話題ごとに検索"] : []),
        ...(option.blendSimilarity ? ["通常の類似度も使う"] : []),
        ...(option.weightedEdges ? ["似ているほど線を短くする"] : []),
        ...(option.distinctKeywords ? ["色の偏りを減らす"] : []),
        ...(option.stableLayout ? ["図の形を安定させる"] : []),
        ...(option.keepAspect ? ["縦横比を保つ"] : []),
        ...(option.removeOverlaps ? ["重なり除去"] : [])
    ].join("・");
    updateWeightedEdges(option);
    updateModeLinks(query);
    const mapButton = /** @type {HTMLButtonElement | null} */ (document.querySelector("#open-in-map"));
    if (mapButton) mapButton.hidden = !query.text.trim();

    let change = "";
    if (shown && shown.text !== query.text) change = "文章";
    else if (shown && shown.option !== describeOption(option)) change = "設定";
    const notice = document.querySelector("#generation-stale");
    notice.hidden = !change;
    notice.textContent = change ? `${change}を変更しました。もう一度生成すると、図に反映されます。` : "";
}

/* 「似ているほど線を短くする」を選べるかどうかと、その説明を表示する関数 */
function updateWeightedEdges(option)
{
    const input = /** @type {HTMLInputElement | null} */ (document.querySelector("#weighted-edges"));
    if (!input) return;
    const canWeight = springVisuals.includes(option.visual);
    input.disabled = !canWeight;
    const weightedNote = document.querySelector("#weighted-edges-note");
    weightedNote.hidden = canWeight && !option.weightedEdges;
    weightedNote.textContent = canWeight
        ? "KKCE、「縦横比を保つ」、「配置後に重なりを除去」と一緒に使うのがおすすめです。図の引き伸ばしや丸の重なりで、長さの違いが分かりにくくなるのを防げます。"
        : "「似ているほど線を短くする」は、KKとKKCEだけで使えます。";
}

/* 設定が同じかどうかを比べるための文字列。単語の重みは、変えた順番によらず同じにする */
function describeOption(option)
{
    return JSON.stringify({ ...option, weights: Object.entries(option.weights).sort(([a], [b]) => a < b ? -1 : 1) });
}

/* 1列の画面で、グラフが見えていなければ、グラフまで動かす関数 */
function revealGraph()
{
    if (!matchMedia("(max-width: 1000px)").matches) return;
    const workspace = document.querySelector(graphWorkspaceId);
    const { top } = workspace.getBoundingClientRect();
    if (top >= 0 && top < window.innerHeight / 3) return;
    const isReduced = matchMedia("(prefers-reduced-motion: reduce)").matches;
    workspace.scrollIntoView({ block: "start", behavior: isReduced ? "auto" : "smooth" });
}

/* フォームデータの処理関数 */
export async function handleFormSubmit(event)
{
    // リダイレクトを無効化
    event.preventDefault();
    if (store.isGenerating) return;
    const generationStart = performance.now();

    const isRestoring = store.isRestoringConditions;
    store.isRestoringConditions = false;

    setGenerating(true);
    setGenerationStatus("");
    try
    {
        await store.queryFileLoading;
        const query = getQueryInput();
        if (!query.text.trim()) {
            setGenerationStatus("文章を入力するか、ファイルを読み込んでください。", true);
            document.querySelector("#query-text").focus();
            return;
        }

        store.networkOption = getNetworkOption(query);

        // サーバー側に送信するクエリ文書
        const uploadDocument = {
            name       : `1 ${query.name}`,
            normalText : query.text,
            wakachiText: await getWakachiSentence(query.text)
        };
        const key = JSON.stringify([query.text, describeOption(store.networkOption)]);
        const previous = getPreviousPositions(key);
        const requestPayload = createRequestPayload(uploadDocument, store.networkOption, previous);
        const validationResult = validateUploadDocument(uploadDocument, requestPayload);
        if (!validationResult.valid) {
            setGenerationStatus(`入力データが上限を超えています。${validationResult.errors.join("、")}`, true);
            return;
        }

        // バックエンド側からのレスポンスを取得して DOM を更新
        const result = await generateNetWork(uploadDocument, null, previous);
        if (!result.success) {
            showGenerationFailure(result.message);
            return;
        }

        shown = { text: query.text, option: describeOption(store.networkOption) };
        stableGraph = store.networkOption.stableLayout
            ? { key, previous, positions: toPositions(result.responseJson.nodes, store.networkOption) }
            : null;
        const generationMs = performance.now() - generationStart;
        const generationSec = (generationMs / 1000).toFixed(2);
        const visualLabel = visualLabelMap[store.networkOption.visual] || store.networkOption.visual;
        const graphLabel = graphLabelMap[store.networkOption.graph] || store.networkOption.graph;
        setLatestGraphInfo(query, store.networkOption);
        const isTextInUrl = saveConditionsToUrl(query, store.networkOption, isRestoring);
        const overlapLabel = store.networkOption.removeOverlaps ? "・「重なり除去」" : "";
        const aspectLabel = store.networkOption.keepAspect ? "・「縦横比を保つ」" : "";
        const stableLabel = store.networkOption.stableLayout ? "・「図の形を安定させる」" : "";
        const distinctLabel = store.networkOption.distinctKeywords ? "・「色の偏りを減らす」" : "";
        const blendLabel = store.networkOption.blendSimilarity ? "・「通常の類似度も使う」" : "";
        const weightedLabel = store.networkOption.weightedEdges ? "・「似ているほど線を短くする」" : "";
        const rankingLabel = store.networkOption.ranking === "TFIDF" ? "" : `・「${rankingLabelMap[store.networkOption.ranking]}」`;
        const topicLabel = store.networkOption.splitTopics ? `・「話題ごとに検索（${store.topics.length}個）」` : "";
        const weightLabel = store.wordWeights.size > 0 ? `・「${store.wordWeights.size}語の重みを変更」` : "";
        setGenerationStatus(`「${query.name}」・「${visualLabel}」・「${graphLabel}」・「${store.networkOption.search}件」${overlapLabel}${aspectLabel}${stableLabel}${distinctLabel}${blendLabel}${weightedLabel}${rankingLabel}${topicLabel}${weightLabel}のグラフを「${generationSec}秒」で生成済み` +
            (isTextInUrl ? "" : `（文章が${maxUrlTextLength.toLocaleString("ja-JP")}文字を超えるため、URLに残したのは設定だけです）`));
        updateLogGeneration(result.logRecord, {
            fileName: query.name,
            visual: visualLabel,
            graph: graphLabel,
            search: `${store.networkOption.search}件`,
            removeOverlaps: store.networkOption.removeOverlaps,
            keepAspect: store.networkOption.keepAspect,
            stableLayout: store.networkOption.stableLayout,
            distinctKeywords: store.networkOption.distinctKeywords,
            blendSimilarity: store.networkOption.blendSimilarity,
            weightedEdges: store.networkOption.weightedEdges,
            ranking: store.networkOption.ranking,
            splitTopics: store.networkOption.splitTopics,
            elapsedMs: Math.round(generationMs),
            elapsedSeconds: Number(generationSec)
        });
        revealGraph();
    }
    catch (error)
    {
        console.error("Generation error:", error);
        showGenerationFailure(error?.message);
    }
    finally
    {
        setGenerating(false);
    }
}
