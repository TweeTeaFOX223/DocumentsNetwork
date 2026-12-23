// 追加の検討。文書以外のグラフを、いくつかの配置方法で描いて比べる
import { postJson } from "./api.js";
import { createCsvButton, createGraphFigure, createHeader, createTable } from "./compare.js";
import { connectionErrorMessage, visualLabelMap } from "./constants.js";
import { createTextElement, find } from "./dom.js";
import { getVisualizationQualityMetrics } from "./quality-metrics.js";
import { currentCollection } from "./store.js";

const methods = [
    { code: "KK", name: visualLabelMap.KK, isDefault: true },
    { code: "KKCE", name: visualLabelMap.KKCE, isDefault: true },
    { code: "CE", name: visualLabelMap.CE, isDefault: true },
    { code: "SGD", name: visualLabelMap.SGD, isDefault: true },
    { code: "TFDP", name: visualLabelMap.TFDP, isDefault: true },
    { code: "MDS", name: visualLabelMap.MDS, isDefault: false },
    { code: "SE", name: visualLabelMap.SE, isDefault: false }
];
/** @typedef {{ key: string, name: string, digits: number, isHigh?: boolean, isPercent?: boolean }} Metric */
// isHighは、大きいほど良い指標
/** @type {Metric[]} */
const metrics = [
    { key: "neighborhood", name: "近傍の保存率", digits: 3, isHigh: true },
    { key: "stress", name: "ストレス", digits: 4 },
    { key: "crossings", name: "交差数", digits: 0 },
    { key: "intruders", name: "紛らわしい点の数", digits: 1 },
    { key: "hiddenShare", name: "隠れた割合", digits: 1, isPercent: true },
    { key: "overlapPairs", name: "on", digits: 0 },
    { key: "cv", name: "cv", digits: 1 }
];
const ownGraph = "";
// 検索対象のデータから作る共起ネットワーク。公開グラフの名前には使われない文字にする
const wordGraph = "@words";
const nodeColor = "#1b64be";

/** @typedef {{ code: string, name: string, values: Record<string, number>, reply?: import("./types.js").StudyReply }} Row */

/** @type {import("./types.js").StudySample[]} */
let samples = [];
/** @type {AbortController | null} */
let running = null;

const getSampleName = () => find("#study-graph", HTMLSelectElement).value;

function setStatus(text, isError = false)
{
    const status = document.querySelector("#study-status");
    status.textContent = text;
    status.classList.toggle("is-error", isError);
}

/** @param {Metric} metric */
function formatMetric({ digits, isPercent }, value)
{
    if (!Number.isFinite(value)) return "—";
    return isPercent ? `${(value * 100).toFixed(digits)}%` : value.toFixed(digits);
}

async function loadSamples()
{
    const select = find("#study-graph", HTMLSelectElement);
    try {
        const response = await fetch("./api/study").catch(() => {
            throw new Error(connectionErrorMessage);
        });
        if (!response.ok) throw new Error(`グラフの一覧を読み込めませんでした（HTTP ${response.status}）。`);
        samples = await response.json();
    } catch (error) {
        // 一覧がなくても、自分のグラフは試せる
        setStatus(error.message, true);
    }
    select.replaceChildren(
        ...samples.map(({ name, title, nodes, edges }) => new Option(`${title}（${name}、点${nodes}・線${edges}）`, name)),
        new Option("検索対象のデータの共起ネットワーク（一緒に出てくる単語）", wordGraph),
        new Option("自分のグラフを入力する", ownGraph)
    );
    if (samples.some((sample) => sample.name === "lesmis")) select.value = "lesmis";
    showOwnGraph();
}

function showOwnGraph()
{
    document.querySelector("#study-own").hidden = getSampleName() !== ownGraph;
}

async function runStudy()
{
    if (running) return;
    const chosen = methods.filter(({ code }) => find(`#study-method-${code}`, HTMLInputElement).checked);
    const seed = Number(find("#study-seed", HTMLInputElement).value);
    const sample = samples.find(({ name }) => name === getSampleName());
    const isWords = getSampleName() === wordGraph;
    let edges = find("#study-edges", HTMLTextAreaElement).value;
    if (chosen.length === 0) return setStatus("配置方法を1つ以上選んでください。", true);
    if (!Number.isInteger(seed) || seed < 0 || seed > 4294967295) return setStatus("乱数の種は、0から4294967295までの整数にしてください。", true);
    if (!sample && !isWords && !edges.trim()) return setStatus("線の一覧を入力してください。", true);

    const controller = new AbortController();
    running = controller;
    setRunning(true);
    /** @type {Row[]} */
    const rows = [];
    try {
        if (isWords) {
            setStatus("共起ネットワークを作っています…");
            ({ edges } = await postJson("./api/study/words", { collection: currentCollection, seed }, controller.signal));
        }
        // 計算時間を比べられるように、1つずつ計算する
        for (const { code, name } of chosen) {
            setStatus(`${rows.length + 1}/${chosen.length}「${name}」を計算しています…`);
            const source = sample ? { sample: sample.name } : { edges };
            /** @type {import("./types.js").StudyReply} */
            const reply = await postJson("./api/study", { ...source, layout: code, seed }, controller.signal);
            rows.push({ code, name, reply, values: { ...getVisualizationQualityMetrics({ body: reply }) } });
        }
        setStatus(`${rows.length}種類の配置方法を計算しました。`);
    } catch (error) {
        if (controller.signal.aborted) setStatus(`中止しました（${chosen.length}種類のうち${rows.length}種類を計算済み）。`, true);
        else setStatus(error.message, true);
    } finally {
        running = null;
        setRunning(false);
    }
    if (rows.length > 0) showResult(rows, sample, seed, isWords);
}

function setRunning(isRunning)
{
    find("#run-study", HTMLButtonElement).disabled = isRunning;
    document.querySelector("#cancel-study").hidden = !isRunning;
}

/** @param {Row[]} rows */
function showResult(rows, sample, seed, isWords)
{
    const { nodes, edges, dropped } = rows[0].reply;
    /** @type {Row[]} */
    const published = (sample?.published ?? []).map(({ method, ...values }) => ({
        code: method, name: `${method}（作者が公開している配置）`, values
    }));
    const all = [...rows, ...published];
    /** @param {Row} row */
    const formatSeconds = ({ reply }) => reply ? `${reply.seconds.toFixed(2)}秒` : "—";
    const table = createTable("配置方法ごとの評価",
        ["配置方法", ...metrics.map(({ name, isHigh }) => `${name}${isHigh ? "↑" : "↓"}`), "計算時間"],
        all.map((row) => [row.name, ...metrics.map((metric) => formatMetric(metric, row.values[metric.key])), formatSeconds(row)]));
    markBest(table, all);

    const title = sample ? sample.title : isWords ? "検索対象のデータの共起ネットワーク" : "入力したグラフ";
    const notes = [
        `${title}（点${nodes.length}・線${edges.length}）です。↑は大きいほど、↓は小さいほど良い指標で、太字は列の中で最も良い値です。丸にカーソルを当てると、同じ点と、線で結ばれた点をすべての図で強調します。`,
        ...(isWords ? ["無作為に選んだ最大600件の文書でよく出る単語（最大120語）を、同じ文書に出る度合いの大きい順に、最大240本の線で結びました。乱数の種を変えると、使う文書が変わります。"] : []),
        ...(dropped > 0 ? [`線でつながっていない${dropped}個の点を除き、最も大きなつながりだけを描いています。`] : []),
        ...(published.length > 0 ? ["「作者が公開している配置」は、t-FDPの作者が公開しているtsNETとt-FDPの配置を、このアプリと同じ描画領域と定義で採点した値です（5回の平均）。「t-FDP」の行は、このアプリの実装による値です。"] : [])
    ];
    const graphs = createTextElement("div", "compare-graphs study-graphs", "");
    graphs.append(...rows.map(({ name, reply, values }) => createGraphFigure(
        `${name}　近傍の保存率 ${formatMetric(metrics[0], values.neighborhood)}　ストレス ${formatMetric(metrics[1], values.stress)}`,
        reply.nodes, reply.edges, (node) => ({ color: nodeColor, title: node.label }))));
    bindFocus(graphs, edges);
    const csv = createCsvButton("追加の検討", () => [
        ["グラフ", "点の数", "線の数", "配置方法", "乱数の種", ...metrics.map(({ name, isPercent }) => isPercent ? `${name}(%)` : name), "計算時間(秒)"],
        ...all.map(({ name, values, reply }) => [
            sample?.name ?? title, nodes.length, edges.length, name, reply ? seed : "",
            ...metrics.map(({ key, isPercent }) => Number.isFinite(values[key]) ? Number((values[key] * (isPercent ? 100 : 1)).toFixed(4)) : ""),
            reply ? Number(reply.seconds.toFixed(3)) : ""
        ])
    ]);
    const section = document.querySelector("#study-result");
    section.replaceChildren(
        createHeader("study-result-title", "配置の比較", csv),
        ...notes.map((note) => createTextElement("p", "compare-note", note)), table, graphs);
    section.hidden = false;
    section.scrollIntoView({ block: "nearest" });
}

/* 表の各列で、最も良い値を太字にする関数。表示が同じ値は、すべて太字にする */
function markBest(table, rows)
{
    const lines = [...table.querySelectorAll("tbody tr")];
    metrics.forEach((metric, index) => {
        const values = rows.map((row) => row.values[metric.key]).filter(Number.isFinite);
        if (rows.length < 2 || values.length === 0) return;
        const best = formatMetric(metric, metric.isHigh ? Math.max(...values) : Math.min(...values));
        lines.forEach((line) => {
            const cell = line.children[index + 1];
            cell.classList.toggle("is-best", cell.textContent === best);
        });
    });
}

/* 丸にカーソルを当てたとき、同じ点と、線で結ばれた点を、すべての図で強調する関数 */
function bindFocus(graphs, edges)
{
    const neighbors = new Map();
    for (const { sourceId, targetId } of edges) {
        neighbors.set(sourceId, [...(neighbors.get(sourceId) ?? []), targetId]);
        neighbors.set(targetId, [...(neighbors.get(targetId) ?? []), sourceId]);
    }
    const circles = [...graphs.querySelectorAll("circle")];
    const show = (id) => {
        const near = new Set(neighbors.get(id));
        graphs.classList.toggle("has-focus", id !== null);
        circles.forEach((circle) => {
            const own = Number(circle.dataset.id);
            circle.classList.toggle("is-focus", own === id);
            circle.classList.toggle("is-near", near.has(own));
        });
    };
    graphs.addEventListener("pointerover", (event) => {
        const target = /** @type {Element} */ (event.target);
        show(target instanceof SVGCircleElement ? Number(target.dataset.id) : null);
    });
    graphs.addEventListener("pointerleave", () => show(null));
}

export function setupStudy()
{
    document.querySelector("#study-methods").append(...methods.map(({ code, name, isDefault }) => {
        const label = createTextElement("label", "option-item", "");
        const input = document.createElement("input");
        input.type = "checkbox";
        input.id = `study-method-${code}`;
        input.checked = isDefault;
        label.append(input, name);
        return label;
    }));
    document.querySelector("#study-graph").addEventListener("change", showOwnGraph);
    document.querySelector("#run-study").addEventListener("click", runStudy);
    document.querySelector("#cancel-study").addEventListener("click", () => running?.abort());
    return loadSamples();
}
