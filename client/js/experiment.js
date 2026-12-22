// 全設定の実験
import { getNetworkOption } from "./conditions.js";
import { boxNetworkId, graphLabelMap, rankingLabelMap, visualLabelMap } from "./constants.js";
import { downloadFile, find, getNowTokyoFileStamp, loadLibrary, toSafeFileName } from "./dom.js";
import { buildCurrentGraphSvgSource, getOptionSuffix, setLatestGraphInfo } from "./export.js";
import { setGenerating, setGenerationStatus } from "./generation.js";
import { setGraphWorkspaceLocked } from "./layout.js";
import { updateLogGeneration } from "./log.js";
import { getQueryInput } from "./query.js";
import { generateNetWork, getWakachiSentence } from "./request.js";
import { store } from "./store.js";

let experimentCancelRequested = false;

function ensureExperimentProgressPopup()
{
    let popup = document.querySelector("#experiment-progress-popup");
    if (popup) return popup;

    popup = document.createElement("section");
    popup.id = "experiment-progress-popup";
    popup.className = "experiment-progress-popup is-hidden";
    popup.innerHTML = `
        <div class="experiment-progress-header">
            <div class="experiment-progress-title">全設定の実験の進捗</div>
            <button id="experiment-cancel-button" class="button is-danger is-small experiment-progress-cancel" type="button">中止</button>
        </div>
        <div id="experiment-progress-message" class="experiment-progress-message"></div>
    `;
    document.body.appendChild(popup);

    const cancelButton = find("#experiment-cancel-button", HTMLButtonElement, popup);
    cancelButton.addEventListener("click", () => {
        experimentCancelRequested = true;
        cancelButton.disabled = true;
        const message = popup.querySelector("#experiment-progress-message");
        if (message) {
            message.textContent = `${message.textContent}\n中止リクエストを受け付けました。現在の処理完了後に停止します。`;
        }
    });
    return popup;
}

function showExperimentProgressPopup(message)
{
    const popup = ensureExperimentProgressPopup();
    find("#experiment-cancel-button", HTMLButtonElement, popup).disabled = false;
    popup.classList.remove("is-hidden");
    const msgEl = popup.querySelector("#experiment-progress-message");
    if (msgEl) msgEl.textContent = message || "";
}

function updateExperimentProgressPopup(message)
{
    const popup = ensureExperimentProgressPopup();
    const msgEl = popup.querySelector("#experiment-progress-message");
    if (msgEl) msgEl.textContent = message || "";
}

function hideExperimentProgressPopup()
{
    const popup = document.querySelector("#experiment-progress-popup");
    if (!popup) return;
    popup.classList.add("is-hidden");
}

export async function runAllCombinationsExperiment()
{
    if (store.isGenerating) return;
    await store.queryFileLoading;
    const query = getQueryInput();
    if (!query.text.trim()) {
        alert("先にクエリ文書を入力してください。");
        return;
    }

    const base = getNetworkOption(query);
    const { removeOverlaps, keepAspect, stableLayout, distinctKeywords, blendSimilarity, ranking } = base;
    const shouldStart = window.confirm(
        "これは実験用機能です。この作業には時間がかかります。" +
        (removeOverlaps ? "\n「配置後に重なりを除去」が選ばれているため、すべての組み合わせで重なりを取り除きます。" : "") +
        (keepAspect ? "\n「縦横比を保つ」が選ばれているため、すべての組み合わせで縦横比を保ちます。" : "") +
        (stableLayout ? "\n「図の形を安定させる」が選ばれているため、すべての組み合わせで使います。" : "") +
        (distinctKeywords ? "\n「色の偏りを減らす」が選ばれているため、すべての組み合わせで使います。" : "") +
        (blendSimilarity ? "\n「通常の類似度も使う」が選ばれているため、すべての組み合わせで使います。" : "") +
        (ranking === "TFIDF" ? "" : `\n検索方法は、すべて「${rankingLabelMap[ranking]}」（論文外）を使います。`)
    );
    if (!shouldStart) return;

    const visuals = ["SE", "MDS", "CE", "KK", "KKCE"];
    const graphs = ["MST", "KNN", "HML", "MKNN"];
    const searches = ["50", "100", "150", "200"];
    const total = visuals.length * graphs.length * searches.length;

    const rootStamp = getNowTokyoFileStamp();

    setGenerating(true);
    experimentCancelRequested = false;
    showExperimentProgressPopup(`開始準備中...\n対象ファイル: ${query.name}\n進捗: 0/${total}`);
    try {
        setGenerationStatus(`全設定の実験を実行中... (0/${total})`);

        const JSZip = await loadLibrary("./vendor/jszip.min.js", "JSZip");
        const zip = new JSZip();
        const wakachiText = await getWakachiSentence(query.text);
        const uploadDocument = {
            name: `1 ${query.name}`,
            normalText: query.text,
            wakachiText: wakachiText
        };

        let done = 0;
        for (const visual of visuals) {
            for (const graph of graphs) {
                for (const search of searches) {
                    if (experimentCancelRequested) {
                        throw new Error("EXPERIMENT_CANCELLED");
                    }
                    const option = { ...base, visual, graph, search };
                    store.networkOption = option;
                    const comboStart = performance.now();
                    const result = await generateNetWork(uploadDocument, option);
                    const comboMs = performance.now() - comboStart;
                    const comboSec = Number((comboMs / 1000).toFixed(2));
                    done += 1;
                    setGenerationStatus(`全設定の実験を実行中... (${done}/${total})`);
                    updateExperimentProgressPopup(
                        `対象ファイル: ${query.name}\n進捗: ${done}/${total}\n完了: ${visual} / ${graph} / ${search}件`
                    );

                    const visualLabel = visualLabelMap[option.visual] || option.visual;
                    const graphLabel = graphLabelMap[option.graph] || option.graph;
                    updateLogGeneration(result.logRecord, {
                        fileName: query.name,
                        visual: visualLabel,
                        graph: graphLabel,
                        search: `${option.search}件`,
                        removeOverlaps,
                        keepAspect,
                        stableLayout,
                        distinctKeywords,
                        blendSimilarity,
                        ranking,
                        elapsedMs: Math.round(comboMs),
                        elapsedSeconds: comboSec,
                        experimentProgress: {
                            done,
                            total
                        }
                    });

                    const dirStamp = getNowTokyoFileStamp();
                    const dirName = `${visual}_${graph}_${search}件${getOptionSuffix(option)}_${dirStamp}`;
                    const dir = zip.folder(dirName);
                    dir.file("request-response-log.json", JSON.stringify(result.logRecord, null, 2));

                    if (result.success) {
                        setLatestGraphInfo(query, option);
                        const svgSource = buildCurrentGraphSvgSource();
                        if (svgSource) dir.file("graph.svg", svgSource);
                    } else {
                        dir.file("graph.svg", "<!-- graph generation failed -->");
                    }
                }
            }
        }

        const zipBlob = await zip.generateAsync({ type: "blob" });
        downloadFile(zipBlob, `実験_${toSafeFileName(query.name)}_${rootStamp}.zip`);
        setGenerationStatus(`全設定の実験が完了しました (${total}/${total})`);
        updateExperimentProgressPopup(`全設定の実験が完了しました。\n対象ファイル: ${query.name}\n進捗: ${total}/${total}`);
    } catch (error) {
        if (String(error && error.message) === "EXPERIMENT_CANCELLED") {
            setGenerationStatus("全設定の実験を中止しました。", true);
            updateExperimentProgressPopup("全設定の実験を中止しました。");
        } else {
            setGenerationStatus("全設定の実験でエラーが発生しました。", true);
            updateExperimentProgressPopup(`全設定の実験でエラーが発生しました。\n${String(error)}`);
        }
        console.error(error);
    } finally {
        setGenerating(false);
        setGraphWorkspaceLocked(!document.querySelector(`${boxNetworkId} svg`));
        setTimeout(() => {
            hideExperimentProgressPopup();
        }, 1800);
    }
}
