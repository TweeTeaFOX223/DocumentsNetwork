// グラフの生成の流れと、状態の表示
import { getNetworkOption, maxUrlTextLength, saveConditionsToUrl } from "./conditions.js";
import { graphLabelMap, graphWorkspaceId, rankingLabelMap, visualLabelMap } from "./constants.js";
import { find } from "./dom.js";
import { setLatestGraphInfo } from "./export.js";
import { clearGraph } from "./graph.js";
import { fitGraphHeight, setGraphWorkspaceLocked } from "./layout.js";
import { updateLogGeneration } from "./log.js";
import { getQueryInput } from "./query.js";
import { createRequestPayload, generateNetWork, getWakachiSentence, validateUploadDocument } from "./request.js";
import { store } from "./store.js";

export function setGenerating(generating)
{
    store.isGenerating = generating;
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

/* 生成に失敗したときに、前のグラフを消して理由を表示する関数 */
function showGenerationFailure(message)
{
    clearGraph();
    fitGraphHeight();
    setGraphWorkspaceLocked(true);
    setGenerationStatus(`グラフを生成できませんでした。${message || "ログを確認してください。"}`, true);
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
        const requestPayload = createRequestPayload(uploadDocument, store.networkOption);
        const validationResult = validateUploadDocument(uploadDocument, requestPayload);
        if (!validationResult.valid) {
            setGenerationStatus(`入力データが上限を超えています。${validationResult.errors.join("、")}`, true);
            return;
        }

        // バックエンド側からのレスポンスを取得して DOM を更新
        const result = await generateNetWork(uploadDocument);
        if (!result.success) {
            showGenerationFailure(result.message);
            return;
        }

        const generationMs = performance.now() - generationStart;
        const generationSec = (generationMs / 1000).toFixed(2);
        const visualLabel = visualLabelMap[store.networkOption.visual] || store.networkOption.visual;
        const graphLabel = graphLabelMap[store.networkOption.graph] || store.networkOption.graph;
        setLatestGraphInfo(query, store.networkOption);
        const isTextInUrl = saveConditionsToUrl(query, store.networkOption, isRestoring);
        const overlapLabel = store.networkOption.removeOverlaps ? "・「重なり除去」" : "";
        const aspectLabel = store.networkOption.keepAspect ? "・「縦横比を保つ」" : "";
        const rankingLabel = store.networkOption.ranking === "TFIDF" ? "" : `・「${rankingLabelMap[store.networkOption.ranking]}」`;
        const weightLabel = store.wordWeights.size > 0 ? `・「${store.wordWeights.size}語の重みを変更」` : "";
        setGenerationStatus(`「${query.name}」・「${visualLabel}」・「${graphLabel}」・「${store.networkOption.search}件」${overlapLabel}${aspectLabel}${rankingLabel}${weightLabel}のグラフを「${generationSec}秒」で生成済み` +
            (isTextInUrl ? "" : `（文章が${maxUrlTextLength.toLocaleString("ja-JP")}文字を超えるため、URLに残したのは設定だけです）`));
        updateLogGeneration(result.logRecord, {
            fileName: query.name,
            visual: visualLabel,
            graph: graphLabel,
            search: `${store.networkOption.search}件`,
            removeOverlaps: store.networkOption.removeOverlaps,
            keepAspect: store.networkOption.keepAspect,
            ranking: store.networkOption.ranking,
            elapsedMs: Math.round(generationMs),
            elapsedSeconds: Number(generationSec)
        });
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
