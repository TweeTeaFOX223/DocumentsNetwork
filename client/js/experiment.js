// 全設定の実験
import { createCsvButton, createHeader, createTable } from "./compare.js";
import { getNetworkOption } from "./conditions.js";
import { boxNetworkId, connectionErrorMessage, graphLabelMap, rankingLabelMap, visualLabelMap } from "./constants.js";
import { createTextElement, downloadFile, find, getNowTokyoFileStamp, toSafeFileName } from "./dom.js";
import { buildCurrentGraphSvgSource, getOptionSuffix, setLatestGraphInfo, toCsv } from "./export.js";
import { setGenerating, setGenerationStatus } from "./generation.js";
import { setGraphWorkspaceLocked } from "./layout.js";
import { keepLogRecord, updateLogGeneration } from "./log.js";
import { formatQualityValue, getVisualizationQualityMetrics } from "./quality-metrics.js";
import { createScatterView, settingList, showQualityScatter, toSettingValues } from "./quality-scatter.js";
import { getQueryInput } from "./query.js";
import { generateNetWork, getWakachiSentence } from "./request.js";
import { store } from "./store.js";
import { createZip } from "./zip.js";

// 「論文外の設定もすべて試す」で、ありとなしの両方を試す設定
const extraKeys = ["blendSimilarity", "keepAspect", "stableLayout", "removeOverlaps", "distinctKeywords"];
// 結果の表とCSVに出す評価の値
const metricList = [
    { key: "cv", name: "cv", digits: 2 },
    { key: "overlapPairs", name: "on", digits: 1 },
    { key: "intruders", name: "紛らわしい文書の数", digits: 1 },
    { key: "hiddenShare", name: "隠れた割合", digits: 3 },
    { key: "stress", name: "ストレス", digits: 3 },
    { key: "neighborhood", name: "近傍の保存率", digits: 3 },
    { key: "crossings", name: "エッジの交差数", digits: 1 }
];

// ZIPの形式で扱えるのは4GBまでのため、超える前に次のファイルに分ける
const maxZipSize = 3_500_000_000;

/** 1通りの結果。図のデータは持たず、評価の値だけを残す
 * @typedef {{ option: import("./types.js").NetworkOption, metrics: Record<string, number | null> | null, seed?: number, elapsedMs: number }} ExperimentResult */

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

/* 試す設定の組み合わせを、すべて返す関数 */
function getCombinations(base, isAllOptions)
{
    const rankings = [...find("#ranking", HTMLSelectElement).options].filter((item) => !item.disabled).map((item) => item.value);
    const choices = {
        visual: Object.keys(visualLabelMap),
        graph: Object.keys(graphLabelMap),
        search: ["50", "100", "150", "200"],
        ranking: isAllOptions ? rankings : [base.ranking],
        ...Object.fromEntries(extraKeys.map((key) => [key, isAllOptions ? [false, true] : [base[key]]]))
    };
    return Object.entries(choices).reduce(
        (options, [key, values]) => options.flatMap((option) => values.map((value) => ({ ...option, [key]: value }))),
        [base]
    );
}

const formatCount = (count) => count.toLocaleString("ja-JP");

/* 選んでいる内容に合わせて、組み合わせの数とボタンの文字を表示する関数 */
export function updateExperimentForm()
{
    const isAllOptions = find("#experiment-all-options", HTMLInputElement).checked;
    const isZipSaved = find("#experiment-save-zip", HTMLInputElement).checked;
    const options = getCombinations(getNetworkOption(getQueryInput()), isAllOptions);
    const rankings = new Set(options.map((option) => option.ranking));
    document.querySelector("#experiment-plan").textContent = isAllOptions
        ? `${formatCount(options.length)}通り：配置方法5 × グラフの種類4 × 検索件数4 × 検索方法${rankings.size}（${[...rankings].map((key) => rankingLabelMap[key]).join("、")}） × ` +
            `「通常の類似度も使う」「縦横比を保つ」「図の形を安定させる」「配置後に重なりを除去」「色の偏りを減らす」のありとなし${2 ** extraKeys.length}。` +
            "数が多いため、通信ログには最後に表示した図だけを残します。"
        : `${options.length}通り：配置方法5 × グラフの種類4 × 検索件数4。ほかの設定は、「詳しい設定」で選んでいるものをすべてに使います。`;
    document.querySelector("#run-all-combinations").textContent =
        `入力中のクエリ文書で全設定の実験(${formatCount(options.length)}通り)を実行${isZipSaved ? "してZIP保存" : ""}`;
}

export function setupExperiment()
{
    document.querySelector("#run-all-combinations").addEventListener("click", runAllCombinationsExperiment);
    document.querySelector("#experiment-all-options").addEventListener("change", updateExperimentForm);
    document.querySelector("#experiment-save-zip").addEventListener("change", updateExperimentForm);
    updateExperimentForm();
}

/* 始める前の確認の文章を作る関数 */
function describePlan(base, total, isAllOptions, isZipSaved)
{
    return [
        `これは実験用機能です。${formatCount(total)}通りの図を作るため、時間がかかります。途中で中止できます。`,
        ...(isAllOptions && isZipSaved ? ["図と通信ログをすべてZIPに入れるため、保存しない場合より時間がかかり、ファイルは数GBになることがあります。"] : []),
        ...(isAllOptions ? [] : [
            ...(base.removeOverlaps ? ["「配置後に重なりを除去」が選ばれているため、すべての組み合わせで重なりを取り除きます。"] : []),
            ...(base.keepAspect ? ["「縦横比を保つ」が選ばれているため、すべての組み合わせで縦横比を保ちます。"] : []),
            ...(base.stableLayout ? ["「図の形を安定させる」が選ばれているため、すべての組み合わせで使います。"] : []),
            ...(base.distinctKeywords ? ["「色の偏りを減らす」が選ばれているため、すべての組み合わせで使います。"] : []),
            ...(base.blendSimilarity ? ["「通常の類似度も使う」が選ばれているため、すべての組み合わせで使います。"] : []),
            ...(base.ranking === "TFIDF" ? [] : [`検索方法は、すべて「${rankingLabelMap[base.ranking]}」（論文外）を使います。`])
        ])
    ].join("\n");
}

/* これまでの速さから、残り時間の目安を返す関数 */
function describeRemaining(startedAt, done, total)
{
    if (done < 10 || done === total) return "";
    const seconds = (performance.now() - startedAt) / done * (total - done) / 1000;
    return `（残り約${seconds < 60 ? `${Math.ceil(seconds)}秒` : `${Math.ceil(seconds / 60)}分`}）`;
}

/* 1通りの図と通信ログを、ZIPに加える関数 */
async function addToZip(zip, option, result)
{
    const dir = `${option.visual}_${option.graph}_${option.search}件${getOptionSuffix(option)}_${getNowTokyoFileStamp()}`;
    await zip.add(`${dir}/request-response-log.json`, JSON.stringify(result.logRecord, null, 2));
    const svgSource = result.success ? buildCurrentGraphSvgSource() : "<!-- graph generation failed -->";
    if (svgSource) await zip.add(`${dir}/graph.svg`, svgSource);
}

/** @param {ExperimentResult[]} results */
function toResultRows(fileName, results)
{
    return [
        ["文章", ...settingList.map(({ name }) => name), ...metricList.map(({ name }) => name), "ノード数", "エッジ数", "乱数の種", "所要時間（ミリ秒）"],
        ...results.map(({ option, metrics, seed, elapsedMs }) => {
            const values = toSettingValues(option);
            return [
                fileName,
                ...settingList.map(({ key, labels }) => key === "search" ? Number(values[key]) : labels[values[key]]),
                ...metricList.map(({ key }) => typeof metrics?.[key] === "number" ? Number(metrics[key].toFixed(4)) : ""),
                metrics?.nodeCount ?? "", metrics?.edgeCount ?? "", seed ?? "", elapsedMs
            ];
        })
    ];
}

/* 結果を、散布図と、設定の値ごとの平均の表で表示する関数 */
function showResults(query, results, total)
{
    const done = results.filter(({ metrics }) => metrics);
    const box = document.querySelector("#experiment-results");
    box.hidden = done.length === 0;
    if (done.length === 0) return;

    const rows = done.map(({ option, metrics }) => ({ settings: toSettingValues(option), metrics }));
    const scatter = document.createElement("div");
    showQualityScatter(scatter, rows.map(({ settings, metrics }) => ({
        cv: metrics.cv, overlapPairs: metrics.overlapPairs, fileName: query.name, settings, isLatest: false
    })), `${formatCount(done.length)}通りの設定の散布図`, createScatterView());

    const averages = settingList.flatMap(({ key, name, labels }) => {
        const groups = Object.keys(labels)
            .map((value) => ({ value, members: rows.filter(({ settings }) => settings[key] === value) }))
            .filter(({ members }) => members.length > 0);
        if (groups.length < 2) return [];
        return groups.map(({ value, members }) => [
            `${name}：${labels[value]}`,
            formatCount(members.length),
            ...metricList.map((metric) => {
                const values = members.map(({ metrics }) => metrics[metric.key]).filter((item) => typeof item === "number");
                return values.length === 0 ? "—" : formatQualityValue(values.reduce((sum, item) => sum + item, 0) / values.length, metric.digits);
            })
        ]);
    });

    const incomplete = done.length < total
        ? `${formatCount(total)}通りのうち、計算できた${formatCount(done.length)}通りの結果です。設定によって件数や組み合わせが偏るため、平均の比較には注意してください。`
        : "";
    box.replaceChildren(
        createHeader("experiment-results-title", "実験の結果", createCsvButton("実験の結果", () => toResultRows(query.name, results))),
        createTextElement("p", "compare-note", `「${query.name}」の結果です。平均は、その値を使ったすべての組み合わせの平均です。cv、on、紛らわしい文書の数、隠れた割合、ストレス、エッジの交差数は小さいほど、近傍の保存率は1に近いほど良い値です。「評価」タブの散布図とは別に、直前の実験の結果だけを表示します。`),
        ...(incomplete ? [createTextElement("p", "quality-panel-note is-warning", incomplete)] : []),
        scatter,
        ...(averages.length > 0 ? [createTable("設定の値ごとの平均", ["設定", "件数", ...metricList.map(({ name }) => name)], averages)] : [])
    );
}

async function runAllCombinationsExperiment()
{
    if (store.isGenerating) return;
    await store.queryFileLoading;
    const query = getQueryInput();
    if (!query.text.trim()) {
        alert("先にクエリ文書を入力してください。");
        return;
    }

    const isAllOptions = find("#experiment-all-options", HTMLInputElement).checked;
    const isZipSaved = find("#experiment-save-zip", HTMLInputElement).checked;
    const base = getNetworkOption(query);
    const combinations = getCombinations(base, isAllOptions);
    const total = combinations.length;
    const totalText = formatCount(total);
    if (!window.confirm(describePlan(base, total, isAllOptions, isZipSaved))) return;

    const rootStamp = getNowTokyoFileStamp();
    /** @type {ExperimentResult[]} */
    const results = [];
    /** 最後に図を描いたときの記録。図と「評価」タブの内容をそろえるために、通信ログに残す
     * @type {import("./types.js").LogRecord | null} */
    let drawnRecord = null;

    setGenerating(true);
    experimentCancelRequested = false;
    showExperimentProgressPopup(`開始準備中...\n対象ファイル: ${query.name}\n進捗: 0/${totalText}`);
    try {
        setGenerationStatus(`全設定の実験を実行中... (0/${totalText})`);

        let zip = isZipSaved ? createZip() : null;
        let zipNumber = 1;
        const saveZip = () => {
            const suffix = zipNumber > 1 ? `_${zipNumber}` : "";
            downloadFile(zip.toBlob(), `実験_${toSafeFileName(query.name)}_${rootStamp}${suffix}.zip`);
        };
        const uploadDocument = {
            name: `1 ${query.name}`,
            normalText: query.text,
            wakachiText: await getWakachiSentence(query.text)
        };

        const startedAt = performance.now();
        for (const option of combinations) {
            if (experimentCancelRequested) {
                throw new Error("EXPERIMENT_CANCELLED");
            }
            const isLast = results.length === total - 1;
            // SVGは画面の図から作るため、ZIPに入れるときは毎回描く
            const isDrawn = isZipSaved || !isAllOptions || isLast;
            if (isDrawn) store.networkOption = option;
            const comboStart = performance.now();
            const result = await generateNetWork(uploadDocument, option, [], { isDrawn, isKept: !isAllOptions });
            const elapsedMs = Math.round(performance.now() - comboStart);
            if (!result.success && result.message === connectionErrorMessage) throw new Error(result.message);
            results.push({
                option,
                metrics: result.success ? getVisualizationQualityMetrics({ body: result.responseJson }) : null,
                seed: result.responseJson?.seed,
                elapsedMs
            });
            const done = results.length;
            setGenerationStatus(`全設定の実験を実行中... (${formatCount(done)}/${totalText})`);
            updateExperimentProgressPopup(
                `対象ファイル: ${query.name}\n進捗: ${formatCount(done)}/${totalText}${describeRemaining(startedAt, done, total)}\n` +
                `完了: ${option.visual} / ${option.graph} / ${option.search}件${getOptionSuffix(option).replaceAll("_", " / ")}`
            );

            const { removeOverlaps, keepAspect, stableLayout, distinctKeywords, blendSimilarity, ranking } = option;
            updateLogGeneration(result.logRecord, {
                fileName: query.name,
                visual: visualLabelMap[option.visual],
                graph: graphLabelMap[option.graph],
                search: `${option.search}件`,
                removeOverlaps,
                keepAspect,
                stableLayout,
                distinctKeywords,
                blendSimilarity,
                ranking,
                elapsedMs,
                elapsedSeconds: Number((elapsedMs / 1000).toFixed(2)),
                experimentProgress: {
                    done,
                    total
                }
            });

            if (result.success && isDrawn) {
                setLatestGraphInfo(query, option);
                drawnRecord = result.logRecord;
            }
            if (zip) {
                await addToZip(zip, option, result);
                if (zip.size > maxZipSize) {
                    saveZip();
                    zip = createZip();
                    zipNumber += 1;
                }
            }
        }

        if (zip) {
            await zip.add("実験の結果.csv", toCsv(toResultRows(query.name, results)));
            saveZip();
        }
        const failed = results.filter(({ metrics }) => !metrics).length;
        const failedText = failed > 0 ? `。${formatCount(failed)}通りは図を作れませんでした` : "";
        setGenerationStatus(`全設定の実験が完了しました (${totalText}/${totalText})${failedText}`, failed > 0);
        updateExperimentProgressPopup(`全設定の実験が完了しました。\n対象ファイル: ${query.name}\n進捗: ${totalText}/${totalText}`);
    } catch (error) {
        if (String(error && error.message) === "EXPERIMENT_CANCELLED") {
            setGenerationStatus("全設定の実験を中止しました。", true);
            updateExperimentProgressPopup("全設定の実験を中止しました。");
        } else {
            setGenerationStatus(`全設定の実験でエラーが発生しました。${error?.message || ""}`, true);
            updateExperimentProgressPopup(`全設定の実験でエラーが発生しました。\n${String(error)}`);
        }
        console.error(error);
    } finally {
        if (drawnRecord) keepLogRecord(drawnRecord);
        showResults(query, results, total);
        setGenerating(false);
        setGraphWorkspaceLocked(!document.querySelector(`${boxNetworkId} svg`));
        setTimeout(() => {
            hideExperimentProgressPopup();
        }, 1800);
    }
}
