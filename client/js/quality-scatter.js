// 評価指標の散布図。横軸と縦軸の指標は、モードによって違う。凡例に設定の一覧を出し、色分けする設定の切り替えと、点の絞り込みを行う
import { graphLabelMap, rankingLabelMap, visualLabelMap } from "./constants.js";
import { mode, modeName } from "./mode.js";
import { escapeQualityHtml, getTicks, getVisualizationQualityMetrics } from "./quality-metrics.js";

const onOffLabels = { false: "なし", true: "あり" };

/* 図の作り方を決める設定。値はすべて文字列で扱い、labelsの順に並べる */
const allSettings = [
    { key: "visual", name: "配置方法", labels: visualLabelMap },
    { key: "graph", name: "グラフの種類", labels: graphLabelMap },
    { key: "search", name: "検索件数", labels: { 50: "50件", 100: "100件", 150: "150件", 200: "200件" } },
    { key: "ranking", name: "検索方法", labels: rankingLabelMap },
    { key: "splitTopics", name: "話題ごとに分けて検索する", labels: onOffLabels },
    { key: "blendSimilarity", name: "通常の類似度も使う", labels: onOffLabels },
    { key: "weightedEdges", name: "似ているほど線を短くする", labels: onOffLabels },
    { key: "keepAspect", name: "縦横比を保つ", labels: onOffLabels },
    { key: "stableLayout", name: "図の形を安定させる", labels: onOffLabels },
    { key: "removeOverlaps", name: "配置後に重なりを除去", labels: onOffLabels },
    { key: "distinctKeywords", name: "色の偏りを減らす", labels: onOffLabels },
    { key: "weights", name: "単語の重み", labels: { false: "普通", true: "変更あり" } }
];
// 図の説明に、いつも表示する設定
const mainKeys = ["visual", "graph", "search"];
/* そのモードで変えられる設定 */
export const settingList = {
    full: allSettings,
    paper: allSettings.filter(({ key }) => mainKeys.includes(key)),
    new: allSettings.filter(({ key }) => !["graph", "weightedEdges", "weights"].includes(key))
}[modeName];

/* 散布図の軸にできる指標。どれも小さいほど良い */
const axisList = {
    cv: { name: "cv", label: "評価項目1: エッジ長の変動係数 cv", digits: 2 },
    overlapPairs: { name: "on", label: "評価項目2: 重なりペア数 on", digits: 0 },
    intruders: { name: "紛らわしい文書の数", label: "紛らわしい文書の数", digits: 1 },
    stress: { name: "ストレス", label: "ストレス", digits: 3 }
};
const [xAxis, yAxis] = mode.axes.map((key) => ({ key, ...axisList[key] }));

/* 散布図の軸に使う値を取り出す関数 */
export function pickAxisValues(metrics)
{
    return { [xAxis.key]: metrics[xAxis.key], [yAxis.key]: metrics[yAxis.key] };
}

// 値の色と形。settingListのlabelsの順に割り当てる。
// 色は、色覚の違いがあっても、どの2色の組み合わせも見分けられるように選んだ。
// 点が重なっても区別できるように、形も変える。形は、半径1の円とほぼ同じ面積の多角形で、4番目は円にする
const marks = [
    { color: "#f8557e", shape: [[-0.89, -0.89], [0.89, -0.89], [0.89, 0.89], [-0.89, 0.89]] },
    { color: "#9e7520", shape: [[0, -1.4], [1.25, 0.85], [-1.25, 0.85]] },
    { color: "#04a3a7", shape: [[0, -1.3], [1.3, 0], [0, 1.3], [-1.3, 0]] },
    { color: "#594beb", shape: null },
    { color: "#256127", shape: [[0, 1.4], [1.25, -0.85], [-1.25, -0.85]] }
];

/** valuesは、横軸と縦軸の指標の値
 * @typedef {{ values: Record<string, number>, fileName: string, settings: Record<string, string>, isLatest: boolean }} ScatterPoint */
/** 表示の状態。hiddenには、隠している値を「設定:値」の形で入れる
 * @typedef {{ colorBy: string, hidden: Set<string> }} ScatterView */

/** @returns {ScatterView} */
export function createScatterView()
{
    return { colorBy: "visual", hidden: new Set() };
}

/* 設定を、散布図で使う文字列の値にする関数 */
export function toSettingValues(option)
{
    return Object.fromEntries(settingList.map(({ key }) => [
        key,
        String(key === "weights" ? Object.keys(option.weights || {}).length > 0 : option[key] ?? false)
    ]));
}

/* 設定を1行で表す関数。論文の方法から変えていない設定は省く */
function describeSettings(settings)
{
    return settingList.flatMap(({ key, name, labels }) => {
        const value = settings[key];
        if (mainKeys.includes(key)) return [labels[value] ?? value];
        if (value === "false" || value === "TFIDF") return [];
        return [value === "true" ? name : labels[value]];
    }).join(" / ");
}

/** 通信ログの図の評価。参考指標は計算に時間がかかるため、一度計算した値を使う
 * @type {WeakMap<object, ReturnType<typeof getVisualizationQualityMetrics>>} */
const logMetrics = new WeakMap();

function getLogMetrics(response)
{
    if (!response) return null;
    if (!logMetrics.has(response)) logMetrics.set(response, getVisualizationQualityMetrics(response, modeName === "new"));
    return logMetrics.get(response);
}

/* 通信ログから、散布図の点を作る関数 */
export function getScatterPointsFromLogs(requestLogs)
{
    return requestLogs.flatMap((log, index) => {
        const metrics = getLogMetrics(log.response);
        if (!metrics) return [];
        const { networkType, graphType, searchNum, ranking = "TFIDF" } = log.request;
        return [{
            values: pickAxisValues(metrics),
            fileName: log.generation?.fileName || log.request.name,
            settings: toSettingValues({ ...log.request, visual: networkType, graph: graphType, search: searchNum, ranking }),
            isLatest: index === requestLogs.length - 1
        }];
    });
}

function renderMark(index, x, y, radius, attributes)
{
    const { color, shape } = marks[index] || { color: "#667788", shape: null };
    if (!shape) return `<circle cx="${x}" cy="${y}" r="${radius}" fill="${color}" ${attributes}></circle>`;
    const points = shape.map(([dx, dy]) => `${x + dx * radius},${y + dy * radius}`).join(" ");
    return `<polygon points="${points}" fill="${color}" ${attributes}></polygon>`;
}

const getMarkIndex = (setting, value) => Object.keys(setting.labels).indexOf(value);

/* 凡例のHTMLを作る関数。値が2種類以上ある設定は、値を押して点を絞り込めるようにする */
function renderLegend(points, view)
{
    const groups = settingList.map((setting) => {
        const counts = new Map();
        points.forEach(({ settings }) => counts.set(settings[setting.key], (counts.get(settings[setting.key]) || 0) + 1));
        const values = [...counts.keys()].sort((a, b) => getMarkIndex(setting, a) - getMarkIndex(setting, b));
        const items = values.map((value) => {
            const id = `${setting.key}:${value}`;
            const mark = setting.key === view.colorBy
                ? `<svg viewBox="-8 -8 16 16" width="14" height="14" aria-hidden="true">${renderMark(getMarkIndex(setting, value), 0, 0, 5.5, "")}</svg>`
                : "";
            const label = `${mark}${escapeQualityHtml(setting.labels[value] ?? value)}`;
            if (values.length === 1 && !view.hidden.has(id)) return `<span>${label}</span>`;
            return `<button type="button" class="scatter-value" data-value="${escapeQualityHtml(id)}" aria-pressed="${!view.hidden.has(id)}">${label}<small>${counts.get(value).toLocaleString("ja-JP")}</small></button>`;
        });
        return `<div class="scatter-setting" role="group" aria-label="${setting.name}"><strong>${setting.name}</strong>${items.join("")}</div>`;
    });
    const options = settingList.map(({ key, name }) =>
        `<option value="${key}"${key === view.colorBy ? " selected" : ""}>${name}</option>`);
    return `
        <div class="quality-legend">
            <strong>凡例</strong>
            <label>点の色と形で分ける設定 <select class="scatter-color-by">${options.join("")}</select></label>
            ${points.some((point) => point.isLatest) ? `<span><i class="is-latest"></i>最新生成</span>` : ""}
            ${view.hidden.size > 0 ? `<button type="button" class="sub-button scatter-reset">絞り込みを解除</button>` : ""}
            <div class="scatter-settings">${groups.join("")}</div>
        </div>
    `;
}

/* 散布図のSVGを作る関数。isLatestの点は、縁を黒くする。後ろの点ほど手前に描く */
function renderPlot(points, title, colorBy)
{
    const width = 900;
    const height = 340;
    const margin = { top: 18, right: 18, bottom: 52, left: 86 };
    const plotWidth = width - margin.left - margin.right;
    const plotHeight = height - margin.top - margin.bottom;
    // 点は数千になることがあるため、Math.maxに展開して渡さない
    const getMax = ({ key }) => points.reduce((max, { values }) => Math.max(max, values[key]), 0) || 1;
    const xTicks = getTicks(getMax(xAxis) * 1.05);
    const yTicks = getTicks(getMax(yAxis) * 1.05);
    const xMax = xTicks[xTicks.length - 1];
    const yMax = yTicks[yTicks.length - 1];

    const xPos = (value) => margin.left + (value / xMax) * plotWidth;
    const yPos = (value) => margin.top + plotHeight - (value / yMax) * plotHeight;

    const xGrid = xTicks.map((value) => {
        const x = xPos(value);
        return `
            <line x1="${x}" y1="${margin.top}" x2="${x}" y2="${margin.top + plotHeight}" stroke="#e3e8ee" stroke-width="1"></line>
            <text x="${x}" y="${height - 18}" text-anchor="middle" font-size="12" fill="#556576">${value}</text>
        `;
    }).join("");
    const yGrid = yTicks.map((value) => {
        const y = yPos(value);
        return `
            <line x1="${margin.left}" y1="${y}" x2="${margin.left + plotWidth}" y2="${y}" stroke="#e3e8ee" stroke-width="1"></line>
            <text x="${margin.left - 16}" y="${y + 4}" text-anchor="end" font-size="12" fill="#556576">${value}</text>
        `;
    }).join("");

    const setting = settingList.find(({ key }) => key === colorBy);
    // 点が多いときは、小さく半透明にして、重なりの濃さが分かるようにする
    const isDense = points.length > 500;
    const dots = points.map((point) => {
        const attributes = point.isLatest
            ? `stroke="#111111" stroke-width="2"`
            : isDense ? `fill-opacity="0.45"` : `stroke="#ffffff" stroke-width="1.2"`;
        const radius = point.isLatest ? 6 : isDense ? 3 : 4.5;
        return `<g><title>${escapeQualityHtml(`${point.fileName}\n${describeSettings(point.settings)}\n${[xAxis, yAxis].map(({ key, name, digits }) => `${name} ${point.values[key].toFixed(digits)}`).join("、")}`)}</title>${
            renderMark(getMarkIndex(setting, point.settings[colorBy]), xPos(point.values[xAxis.key]), yPos(point.values[yAxis.key]), radius, attributes)}</g>`;
    }).join("");

    return `
        <svg class="quality-scatter-svg" viewBox="0 0 ${width} ${height}" role="img" aria-label="${escapeQualityHtml(title)}。横軸は${xAxis.name}、縦軸は${yAxis.name}">
            ${xGrid}
            ${yGrid}
            <rect x="${margin.left}" y="${margin.top}" width="${plotWidth}" height="${plotHeight}" fill="transparent" stroke="#9cadbd" stroke-width="1.5"></rect>
            ${dots}
            <text x="${margin.left + plotWidth / 2}" y="${height - 4}" text-anchor="middle" font-size="12" fill="#425466">${xAxis.label}</text>
            <text x="24" y="${margin.top + plotHeight / 2}" text-anchor="middle" font-size="12" fill="#425466" transform="rotate(-90 24 ${margin.top + plotHeight / 2})">${yAxis.label}</text>
        </svg>
    `;
}

/**
 * 散布図を表示する関数。viewは呼び出し側が持ち、表示し直しても色分けと絞り込みを引き継ぐ
 * @param {HTMLElement} box
 * @param {ScatterPoint[]} allPoints
 * @param {string} title
 * @param {ScatterView} view
 */
export function showQualityScatter(box, allPoints, title, view)
{
    // 線のない図など、指標を計算できない図は除く
    const points = allPoints.filter(({ values }) => mode.axes.every((key) => Number.isFinite(values[key])));
    if (points.length === 0) {
        box.innerHTML = `<div class="quality-empty">評価対象のグラフがまだありません。</div>`;
        return;
    }
    const shown = points.filter(({ settings }) => settingList.every(({ key }) => !view.hidden.has(`${key}:${settings[key]}`)));
    const count = shown.length < points.length
        ? `・${points.length.toLocaleString("ja-JP")}件のうち${shown.length.toLocaleString("ja-JP")}件を表示`
        : "";
    box.innerHTML = `
        <div class="quality-scatter-wrap">
            <div class="quality-scatter-title">${escapeQualityHtml(title)}（左下ほど高評価${count}）</div>
            ${renderLegend(points, view)}
            ${shown.length > 0 ? renderPlot(shown, title, view.colorBy) : `<div class="quality-empty">表示する点がありません。凡例で隠した値を押すと、元に戻ります。</div>`}
        </div>
    `;

    // 作り直すと選んでいた部品がなくなるため、同じ部品を選び直す
    const update = (selector) => {
        showQualityScatter(box, points, title, view);
        box.querySelector(selector)?.focus();
    };
    const select = /** @type {HTMLSelectElement} */ (box.querySelector(".scatter-color-by"));
    select.addEventListener("change", () => {
        view.colorBy = select.value;
        update(".scatter-color-by");
    });
    box.querySelector(".scatter-reset")?.addEventListener("click", () => {
        view.hidden.clear();
        update(".scatter-color-by");
    });
    box.querySelectorAll(".scatter-value").forEach((button) => {
        const { value } = button.dataset;
        button.addEventListener("click", () => {
            if (!view.hidden.delete(value)) view.hidden.add(value);
            update(`[data-value="${CSS.escape(value)}"]`);
        });
    });
}
