// 通信ログと評価の表示
import { rankingLabelMap } from "./constants.js";
import { downloadFile, getNowTokyoFileStamp } from "./dom.js";
import { mode, modeName } from "./mode.js";
import { formatQualityValue, getVisualizationQualityMetrics } from "./quality-metrics.js";
import { createScatterView, getScatterPointsFromLogs, showQualityScatter } from "./quality-scatter.js";

// 通信ログ
const requestLogs = [];
const scatterView = createScatterView();

/* 通信の記録を作る関数。isKeptがfalseなら、通信ログには残さず、呼び出し側に返すだけにする */
export function createLogRecord(requestPayload, isKept = true)
{
    const record = {
        timestamp: new Date().toISOString(),
        request: requestPayload,
        response: null,
        error: null
    };
    if (isKept) keepLogRecord(record);
    return record;
}

/* 記録を通信ログに残す関数。すでに残していれば、何もしない */
export function keepLogRecord(record)
{
    if (requestLogs.includes(record)) return;
    requestLogs.push(record);
    renderDebugPanel();
}

/* 通信ログに残した記録を変えたときに、表示を更新する関数 */
function renderLogRecord(record)
{
    if (requestLogs.includes(record)) renderDebugPanel();
}

export function updateLogResponse(record, response, responseText, responseJson)
{
    record.response = {
        ok: response.ok,
        status: response.status,
        statusText: response.statusText,
        contentType: response.headers.get("Content-Type") || "",
        body: responseJson ?? responseText
    };
    renderLogRecord(record);
}

export function updateLogError(record, errorMessage)
{
    record.error = {
        message: errorMessage,
        at: new Date().toISOString()
    };
    renderLogRecord(record);
}

export function updateLogGeneration(record, generation)
{
    record.generation = generation;
    renderLogRecord(record);
}

function saveLogs(data, filePrefix)
{
    const blob = new Blob([JSON.stringify(data, null, 2)], { type: "application/json;charset=utf-8" });
    downloadFile(blob, `${filePrefix}-${getNowTokyoFileStamp()}.json`);
}

function saveLatestLog()
{
    if (requestLogs.length === 0) {
        alert("保存できるログがありません。");
        return;
    }
    saveLogs(requestLogs[requestLogs.length - 1], "network-log-latest");
}

function saveAllLogs()
{
    if (requestLogs.length === 0) {
        alert("保存できるログがありません。");
        return;
    }
    saveLogs(requestLogs, "network-log-all");
}

function getCategorySummaryFromResponse(response)
{
    if (!response || !response.body || typeof response.body !== "object") return null;
    if (!Array.isArray(response.body.nodes)) return null;

    const counts = new Map();
    response.body.nodes.forEach((node) => {
        const key = (node && typeof node.keyword === "string" && node.keyword.trim() !== "")
            ? node.keyword.trim()
            : "(unknown)";
        counts.set(key, (counts.get(key) || 0) + 1);
    });

    const names = Array.from(counts.keys()).sort((a, b) => a.localeCompare(b, "ja"));
    return {
        categoryCount: names.length,
        categoryNames: names
    };
}

function renderDebugPanel()
{
    const boxQuality = document.querySelector("#box-quality");
    const boxLog = document.querySelector("#box-log");

    const latest = requestLogs.length > 0 ? requestLogs[requestLogs.length - 1] : null;
    const requestText = latest ? JSON.stringify(latest.request, null, 2) : "(まだありません)";
    const responseText = latest
        ? JSON.stringify(latest.response, null, 2)
        : "(まだありません)";
    const errorText = latest && latest.error
        ? JSON.stringify(latest.error, null, 2)
        : "(エラーなし)";
    const generationText = latest && latest.generation
        ? JSON.stringify(latest.generation, null, 2)
        : "(まだありません)";
    const categorySummary = getCategorySummaryFromResponse(latest ? latest.response : null);
    const categorySummaryText = categorySummary
        ? JSON.stringify(categorySummary, null, 2)
        : "(まだありません)";
    const latestMetrics = latest ? getVisualizationQualityMetrics(latest.response, mode.metrics.includes("stress")) : null;
    const overlapRemovedNote = latest?.request?.removeOverlaps
        ? `<div class="quality-panel-note is-warning">このグラフは、配置後にノードの重なりを取り除いています（論文外の処理）。on はほぼ0になるため、配置方法同士の比較には、取り除かない結果を使ってください。</div>`
        : "";
    const aspectNote = latest?.request?.keepAspect
        ? `<div class="quality-panel-note is-warning">このグラフは、配置の縦横比を保って描いています（論文外の処理）。cv とストレスは、縦と横を別々に広げる論文の描き方より小さくなりやすいため、論文の方法の結果とは直接比べられません。</div>`
        : "";
    const stableNote = latest?.request?.stableLayout
        ? `<div class="quality-panel-note is-warning">このグラフは、図の形を安定させる処理を使っています（論文外の処理）。KK と KKCE では、計算を始める配置が論文の方法と異なるため、cv とストレスが小さくなりやすくなります。</div>`
        : "";
    const blendNote = latest?.request?.blendSimilarity
        ? `<div class="quality-panel-note is-warning">このグラフは、通常の類似度も使って線を結んでいます（論文外の処理）。線の結び方が論文の方法と異なるため、cv と on を論文の方法の結果と比べるときは注意してください。</div>`
        : "";
    const weightedNote = latest?.request?.weightedEdges
        ? `<div class="quality-panel-note is-warning">このグラフは、似ている文書を結ぶ線ほど短くしています（論文外の処理）。cv は線の長さがそろうほど小さくなる指標のため、長さに差を付けるこの描き方の良し悪しは、cv では判断できません。</div>`
        : "";
    const rankingNote = latest?.request?.ranking || latest?.request?.weights
        ? `<div class="quality-panel-note is-warning">このグラフは、論文外の検索条件（${latest.request.ranking ? rankingLabelMap[latest.request.ranking] : "単語の重みの変更"}）で選んだ文書を使っています。論文の方法の結果と比べるときは注意してください。</div>`
        : "";
    const latestSize = latestMetrics ? `
        <div class="quality-metric-card">
            <div class="quality-metric-label">対象サイズ</div>
            <div class="quality-metric-value">${latestMetrics.nodeCount} / ${latestMetrics.edgeCount}</div>
            <div class="quality-metric-sub">ノード数 / エッジ数</div>
            <div class="quality-metric-sub">今回の評価対象に含まれるノード数とエッジ数です。</div>
        </div>` : "";
    // 論文の評価項目と、論文外の設定についての注意。新規モードでは、cvとonを使わないため表示しない
    const paperSection = !latestMetrics || modeName === "new" ? "" : `
        <div class="quality-panel-note">
            論文に基づき、評価項目1はエッジ長の変動係数（cv）、評価項目2はノード重なりペア数（on）で算出しています。
        </div>
        ${overlapRemovedNote}
        ${aspectNote}
        ${stableNote}
        ${blendNote}
        ${weightedNote}
        ${rankingNote}
        <div class="quality-section">
            <div class="quality-section-title">生成中のグラフの定量評価</div>
            <div class="quality-section-note">現在表示している 1 件のグラフについて、cv と on を算出しています。</div>
            <div class="quality-metric-grid">
                <div class="quality-metric-card">
                    <div class="quality-metric-label">評価項目1</div>
                    <div class="quality-metric-value">${latestMetrics.cv.toFixed(2)}</div>
                    <div class="quality-metric-sub">エッジ長の変動係数 cv</div>
                    <div class="quality-metric-sub">小さいほど、辺の長さのばらつきが小さい配置です。</div>
                </div>
                <div class="quality-metric-card">
                    <div class="quality-metric-label">評価項目2</div>
                    <div class="quality-metric-value">${latestMetrics.overlapPairs}</div>
                    <div class="quality-metric-sub">重なりペア数 on</div>
                    <div class="quality-metric-sub">小さいほど、ノード同士の重なりが少ない配置です。</div>
                </div>
                <div class="quality-metric-card">
                    <div class="quality-metric-label">平均エッジ長</div>
                    <div class="quality-metric-value">${latestMetrics.meanEdgeLength.toFixed(2)}</div>
                    <div class="quality-metric-sub">ピクセル単位</div>
                    <div class="quality-metric-sub">描画されている辺の長さの平均値です。</div>
                </div>
                ${latestSize}
            </div>
        </div>`;
    const referenceSection = !latestMetrics || modeName === "paper" ? "" : `
        <div class="quality-section">
            <div class="quality-section-title">${modeName === "new" ? "表示中のグラフの評価" : "参考指標（論文外）"}</div>
            <div class="quality-section-note">${modeName === "new"
                ? "研究の評価項目（線の長さのばらつき cv と、重なりの数 on）では見逃すことがある、図の崩れや読み誤りやすさを確かめる指標です。計算による値で、人の見やすさとの関係は、このアプリでは確かめていません。"
                : "論文の評価項目ではありません。cv と on とは別の観点から配置を確かめるために表示しています。"}</div>
            <div class="quality-metric-grid">
                <div class="quality-metric-card">
                    <div class="quality-metric-label">紛らわしい文書の数</div>
                    <div class="quality-metric-value">${formatQualityValue(latestMetrics.intruders, 1)}</div>
                    <div class="quality-metric-sub">エッジで結ばれた文書より近くに、結ばれていない文書が平均で何件あるかを表します。0に近いほど、近くの文書を関連する文書とみなしやすい配置です。</div>
                </div>
                <div class="quality-metric-card">
                    <div class="quality-metric-label">隠れた割合</div>
                    <div class="quality-metric-value">${latestMetrics.hiddenShare === null ? "-" : `${formatQualityValue(latestMetrics.hiddenShare * 100, 1)}%`}</div>
                    <div class="quality-metric-sub">ノードの面積のうち、ほかのノードとの重なりで隠れる割合の平均です。on では分からない、重なりの程度を表します。</div>
                </div>
                <div class="quality-metric-card">
                    <div class="quality-metric-label">ストレス</div>
                    <div class="quality-metric-value">${formatQualityValue(latestMetrics.stress, 3)}</div>
                    <div class="quality-metric-sub">0に近いほど、グラフ上の距離（たどるエッジの本数）を配置上の距離で保っています。</div>
                </div>
                <div class="quality-metric-card">
                    <div class="quality-metric-label">近傍の保存率</div>
                    <div class="quality-metric-value">${formatQualityValue(latestMetrics.neighborhood, 3)}</div>
                    <div class="quality-metric-sub">1に近いほど、エッジで結ばれたノードが配置上でも近くにあります。</div>
                </div>
                <div class="quality-metric-card">
                    <div class="quality-metric-label">エッジの交差数</div>
                    <div class="quality-metric-value">${latestMetrics.crossings}</div>
                    <div class="quality-metric-sub">少ないほど、エッジをたどりやすい配置です。</div>
                </div>
                ${modeName === "new" ? latestSize : ""}
            </div>
        </div>`;
    const qualityPanelHtml = latestMetrics
        ? `
            <div class="quality-panel">
                <div class="quality-panel-header">可視化の品質の評価（定量評価）</div>
                ${paperSection}
                ${referenceSection}
                <div class="quality-section">
                    <div class="quality-section-title">蓄積されたグラフの比較散布図</div>
                    <div class="quality-section-note">過去に生成した複数のグラフを比較します。凡例では、点の色と形で分ける設定を選べます。値を押すと、その値の点を隠せます。</div>
                    <div id="quality-scatter"></div>
                </div>
            </div>
        `
        : `
            <div class="quality-panel">
                <div class="quality-panel-header">可視化の品質の評価（定量評価）</div>
                <div class="quality-empty">グラフ生成後に、${modeName === "new" ? "紛らわしい文書の数、隠れた割合、ストレス、近傍の保存率、エッジの交差数" : "エッジ長の変動係数（cv）と重なりペア数（on）"}を表示します。</div>
            </div>
        `;

    boxQuality.innerHTML = qualityPanelHtml;
    const scatter = boxQuality.querySelector("#quality-scatter");
    if (scatter) showQualityScatter(scatter, getScatterPointsFromLogs(requestLogs), "蓄積されたグラフの比較散布図", scatterView);
    boxLog.querySelector("#save-all-logs").textContent = `すべてのログを保存 (${requestLogs.length})`;
    boxLog.querySelector("#debug-request").textContent = requestText;
    boxLog.querySelector("#debug-response").textContent = responseText;
    boxLog.querySelector("#debug-generation").textContent = generationText;
    boxLog.querySelector("#debug-category-summary").textContent = categorySummaryText;
    boxLog.querySelector("#debug-error").textContent = errorText;
}

export function setupLogPanel()
{
    document.querySelector("#save-latest-log").addEventListener("click", saveLatestLog);
    document.querySelector("#save-all-logs").addEventListener("click", saveAllLogs);
    renderDebugPanel();
}
