// 手法の比較。配置方法の比較(cvとon)と、類似貢献度の集まり方の比較
import { fetchDocument, postJson } from "./api.js";
import { categoryPalette, otherCategoryColor } from "./color.js";
import { bindConcentrationChart, getReach, renderConcentrationChart } from "./concentration-chart.js";
import { getNetworkOption } from "./conditions.js";
import { graphLabelMap, rankingLabelMap, springVisuals, visualLabelMap } from "./constants.js";
import { createTextElement, downloadFile, find, getNowTokyoFileStamp } from "./dom.js";
import { toCsv } from "./export.js";
import { getVisualizationQualityMetrics } from "./quality-metrics.js";
import { createScatterView, showQualityScatter, toSettingValues } from "./quality-scatter.js";
import { getQueryInput } from "./query.js";
import { createRequestPayload } from "./request.js";
import { currentCollection, store } from "./store.js";

// 論文で比べている配置方法
const visuals = ["SE", "MDS", "CE", "KK"];
const maxTexts = 20;
const reachLevels = [0.3, 0.5, 0.8];
const rankSamples = [1, 5, 10, 20, 50, 100, 200, 500, 1000];

/**
 * 実行した結果。1つの文章につき1件で、失敗したときは error に理由が入る
 * @template T
 * @typedef {{ text: import("./types.js").Query, result?: T, error?: string }} Outcome
 */
/** @typedef {{ visual: string, response: import("./types.js").GraphResponse, cv: number, overlapPairs: number, nodeCount: number, edgeCount: number }} Cell */

/** @type {import("./types.js").Query[]} */
let randomTexts = [];
/** @type {AbortController | null} */
let running = null;

function getSource()
{
    return find('input[name="compare-source"]:checked', HTMLInputElement).value;
}

function setStatus(text, isError = false)
{
    const status = document.querySelector("#compare-status");
    status.textContent = text;
    status.classList.toggle("is-error", isError);
}

/* 比較に使う文章を返す関数 */
async function getTexts(signal)
{
    const source = getSource();
    if (source === "random") return pickRandomTexts(signal);
    if (source === "files") {
        const files = [...find("#compare-files", HTMLInputElement).files];
        if (files.length === 0) throw new Error("比較に使うファイルを選んでください。");
        if (files.length > maxTexts) throw new Error(`ファイルは${maxTexts}個まで選べます（${files.length}個選ばれています）。`);
        return Promise.all(files.map(async (file) => ({ name: file.name, text: await file.text() })));
    }
    await store.queryFileLoading;
    const query = getQueryInput();
    if (!query.text.trim()) throw new Error("「クエリ文書」に文章を入力するか、ほかの選び方に変えてください。");
    return [query];
}

/* 検索対象の文書を、重複しないように無作為に選ぶ関数。選び直すまでは、前に選んだ文書を使う */
async function pickRandomTexts(signal)
{
    const count = Number(find("#compare-count", HTMLInputElement).value);
    if (!Number.isInteger(count) || count < 1 || count > maxTexts) {
        throw new Error(`文章の数は、1から${maxTexts}までの整数にしてください。`);
    }
    const collection = currentCollection ? `?collection=${encodeURIComponent(currentCollection)}` : "";
    const response = await fetch(`./api/dataset${collection}`, { signal });
    const { documents, error } = await response.json();
    if (!response.ok) throw new Error(error);
    const picked = randomTexts.slice(0, count);
    const ids = new Set(picked.map((text) => text.documentId));
    const size = Math.min(count, documents);
    while (ids.size < size) ids.add(1 + Math.floor(Math.random() * documents));
    const added = await Promise.all([...ids].slice(picked.length).map((id) => fetchDocument(id, signal)));
    if (added.includes(null)) throw new Error("選んだ文書を読み込めませんでした。");
    randomTexts = [...picked, ...added];
    document.querySelector("#compare-reshuffle").hidden = false;
    return randomTexts;
}

/**
 * 文章を1つずつ処理し、途中経過を表示する関数。中止したときは、そこまでの結果を返す
 * @template T
 * @param {string} name
 * @param {(text: import("./types.js").Query, signal: AbortSignal) => Promise<T>} work
 * @param {(outcomes: Outcome<T>[]) => void} show
 */
async function runForTexts(name, work, show)
{
    if (running) return;
    const controller = new AbortController();
    running = controller;
    setRunning(true);
    setStatus(`${name}：文章を準備しています…`);
    /** @type {Outcome<T>[]} */
    const outcomes = [];
    let total = 0;
    try {
        const texts = await getTexts(controller.signal);
        total = texts.length;
        for (const text of texts) {
            setStatus(`${name}：${outcomes.length + 1}/${total}件目「${text.name}」を計算しています…`);
            try {
                outcomes.push({ text, result: await work(text, controller.signal) });
            } catch (error) {
                if (controller.signal.aborted) throw error;
                outcomes.push({ text, error: error.message });
            }
        }
        const failed = outcomes.filter((outcome) => outcome.error);
        setStatus(failed.length === 0
            ? `${name}：${total}件の文章を計算しました。`
            : `${name}：${total}件のうち${failed.length}件は計算できませんでした。${failed.map(({ text, error }) => `「${text.name}」${error}`).join("、")}`,
        failed.length > 0);
    } catch (error) {
        if (controller.signal.aborted) setStatus(`${name}を中止しました（${total}件のうち${outcomes.length}件を計算済み）。`, true);
        else setStatus(error.message, true);
    } finally {
        running = null;
        setRunning(false);
    }
    if (outcomes.some((outcome) => outcome.result)) show(outcomes);
}

function setRunning(isRunning)
{
    find("#run-layout-comparison", HTMLButtonElement).disabled = isRunning;
    find("#run-concentration", HTMLButtonElement).disabled = isRunning;
    find("#compare-reshuffle", HTMLButtonElement).disabled = isRunning;
    document.querySelector("#cancel-comparison").hidden = !isRunning;
}

/* 見出しの行と、行の配列から表を作る関数。各行の最初の項目を、行の見出しにする */
export function createTable(caption, head, rows)
{
    const table = document.createElement("table");
    table.className = "compare-table";
    table.append(createTextElement("caption", "", caption));
    const addRow = (parent, cells, isHead) => {
        const row = document.createElement("tr");
        cells.forEach((cell, index) => {
            const element = createTextElement(isHead || index === 0 ? "th" : "td", "", String(cell));
            if (element instanceof HTMLTableCellElement && element.tagName === "TH") element.scope = isHead ? "col" : "row";
            row.append(element);
        });
        parent.append(row);
    };
    addRow(table.createTHead(), head, true);
    const body = table.createTBody();
    rows.forEach((row) => addRow(body, row, false));
    const wrap = document.createElement("div");
    wrap.className = "compare-table-wrap";
    // 横に長い表を、キーボードでも動かせるようにする
    wrap.tabIndex = 0;
    wrap.append(table);
    return wrap;
}

export function createCsvButton(name, getRows)
{
    const button = createTextElement("button", "sub-button", "CSVで保存");
    button.type = "button";
    button.addEventListener("click", () => {
        downloadFile(new Blob([toCsv(getRows())], { type: "text/csv;charset=utf-8" }), `${name}_${getNowTokyoFileStamp()}.csv`);
    });
    return button;
}

export function createHeader(id, title, ...actions)
{
    const header = createTextElement("div", "compare-header", "");
    const heading = createTextElement("h3", "", title);
    heading.id = id;
    header.append(heading, ...actions);
    return header;
}

function showSection(selector, ...children)
{
    const section = document.querySelector(selector);
    section.replaceChildren(...children);
    section.hidden = false;
    section.scrollIntoView({ block: "nearest" });
}

const formatWords = (count) => `${count.toLocaleString("ja-JP")}語`;
const average = (values) => values.reduce((sum, value) => sum + value, 0) / values.length;

// ---- 配置方法の比較 ----

/* 論文の方法から変えている条件の名前 */
function describeExtraConditions(option)
{
    return [
        ...(option.graph === "MKNN" ? [graphLabelMap.MKNN] : []),
        ...(option.ranking === "TFIDF" ? [] : [`検索方法は${rankingLabelMap[option.ranking]}`]),
        ...(option.splitTopics ? ["話題ごとに分けて検索する"] : []),
        ...(Object.keys(option.weights).length > 0 ? ["単語の重みを変更"] : []),
        ...(option.blendSimilarity ? ["通常の類似度も使う"] : []),
        ...(option.weightedEdges ? ["似ているほど線を短くする（KKとKKCEだけ）"] : []),
        ...(option.distinctKeywords ? ["色の偏りを減らす"] : []),
        ...(option.stableLayout ? ["図の形を安定させる"] : []),
        ...(option.keepAspect ? ["縦横比を保つ"] : []),
        ...(option.removeOverlaps ? ["配置後に重なりを除去"] : [])
    ];
}

function runLayoutComparison()
{
    const isInput = getSource() === "input";
    const form = getNetworkOption(getQueryInput());
    // 単語の重みは、入力中の文章の単語に付けたものなので、ほかの文章には使わない
    const option = { ...form, weights: isInput ? form.weights : {} };
    return runForTexts("配置方法の比較", async (text, signal) => {
        const uploadDocument = { name: `1 ${text.name}`, normalText: text.text, wakachiText: undefined };
        return Promise.all(visuals.map(async (visual) => {
            const condition = { ...option, visual, weightedEdges: option.weightedEdges && springVisuals.includes(visual), excludeDocument: text.documentId || null };
            /** @type {import("./types.js").GraphResponse} */
            const response = await postJson("./api/graph", createRequestPayload(uploadDocument, condition), signal);
            const { cv, overlapPairs, nodeCount, edgeCount } = getVisualizationQualityMetrics({ body: response }, false);
            return { visual, response, cv, overlapPairs, nodeCount, edgeCount };
        }));
    }, (outcomes) => showLayoutComparison(outcomes, option));
}

/** @param {Outcome<Cell[]>[]} outcomes */
function showLayoutComparison(outcomes, option)
{
    const done = outcomes.filter((outcome) => outcome.result);
    const extra = describeExtraConditions(option);
    const points = done.flatMap(({ text, result }) => result.map((cell) => ({
        values: { cv: cell.cv, overlapPairs: cell.overlapPairs },
        fileName: text.name,
        settings: toSettingValues({ ...option, visual: cell.visual, weightedEdges: option.weightedEdges && springVisuals.includes(cell.visual) }),
        isLatest: false
    })));
    const scatter = document.createElement("div");
    showQualityScatter(scatter, points, `${done.length}件の文章と${visuals.length}種類の配置方法の散布図`, createScatterView());

    const conditions = createTextElement("p", "compare-note",
        `線の結び方は${graphLabelMap[option.graph]}、検索件数は${option.search}件（入力した文章を含む）です。cvは線の長さのばらつき、onは重なっている丸の組の数です。論文の評価では、どちらも小さいほど良い配置とします。`);
    const warning = createTextElement("p", "quality-panel-note is-warning",
        `論文外の条件（${extra.join("、")}）を使っています。論文の方法で比べるときは、「詳しい設定」と「単語の重み」を元に戻してください。`);

    const averages = createTable("配置方法ごとの平均", ["配置方法", "cvの平均", "onの平均"], visuals.map((visual, index) => [
        visualLabelMap[visual],
        average(done.map(({ result }) => result[index].cv)).toFixed(2),
        average(done.map(({ result }) => result[index].overlapPairs)).toFixed(1)
    ]));
    const list = document.createElement("details");
    list.append(
        createTextElement("summary", "", `文章ごとの値（${done.length}件）`),
        createTable("文章ごとの値", ["文章", ...visuals.flatMap((visual) => [`${visual} cv`, `${visual} on`])],
            done.map(({ text, result }) => [text.name, ...result.flatMap((cell) => [cell.cv.toFixed(2), cell.overlapPairs])]))
    );
    const csv = createCsvButton("配置方法の比較", () => [
        ["文章", "データ内の番号", "配置方法", "線の結び方", "検索件数", "cv", "on", "ノード数", "エッジ数", "乱数の種", "論文外の条件"],
        ...done.flatMap(({ text, result }) => result.map((cell) => [
            text.name, text.documentId ?? "", cell.visual, option.graph, Number(option.search),
            Number(cell.cv.toFixed(4)), cell.overlapPairs, cell.nodeCount, cell.edgeCount, cell.response.seed, extra.join("、")
        ]))
    ]);

    showSection("#layout-comparison",
        createHeader("layout-comparison-title", "配置方法の比較", csv),
        conditions, ...(extra.length > 0 ? [warning] : []),
        createSideBySide(done), averages, scatter, list);
}

/* 選んだ文章の図を、配置方法ごとに並べて表示する関数 */
function createSideBySide(done)
{
    const box = createTextElement("div", "compare-graphs-box", "");
    const row = createTextElement("div", "query-actions", "");
    const label = createTextElement("label", "", "図を表示する文章");
    label.htmlFor = "compare-graph-text";
    const select = document.createElement("select");
    select.id = label.htmlFor;
    select.className = "ranking-select compare-graph-text";
    done.forEach(({ text }, index) => select.add(new Option(text.name, String(index))));
    row.append(label, select);
    row.hidden = done.length < 2;
    const graphs = createTextElement("div", "compare-graphs", "");
    const legend = createTextElement("div", "quality-legend", "");
    const show = () => {
        const { result } = done[Number(select.value)];
        const colors = getKeywordColors(result[0].response.nodes);
        legend.replaceChildren(createTextElement("strong", "", "説明語"), ...[...colors].map(([keyword, color]) => {
            const item = createTextElement("span", "", "");
            const dot = document.createElement("i");
            dot.style.background = color;
            item.append(dot, keyword);
            return item;
        }));
        if (new Set(result[0].response.nodes.map((node) => node.keyword)).size > colors.size) {
            const item = createTextElement("span", "", "");
            const dot = document.createElement("i");
            dot.style.background = otherCategoryColor;
            item.append(dot, "ほかの説明語");
            legend.append(item);
        }
        graphs.replaceChildren(...result.map((cell) => createSmallGraph(cell, colors)));
    };
    select.addEventListener("change", show);
    show();
    box.append(row, legend, graphs);
    return box;
}

/* 文書の多い説明語から順に色を割り当てる関数。上に表示中の図と同じ割り当て方 */
function getKeywordColors(nodes)
{
    const counts = new Map();
    nodes.forEach(({ keyword }) => counts.set(keyword, (counts.get(keyword) || 0) + 1));
    return new Map([...counts].sort((a, b) => b[1] - a[1]).slice(0, categoryPalette.length)
        .map(([keyword], index) => [keyword, categoryPalette[index]]));
}

/** @param {Cell} cell */
function createSmallGraph(cell, colors)
{
    const { nodes, edges } = cell.response;
    return createGraphFigure(`${visualLabelMap[cell.visual]}　cv ${cell.cv.toFixed(2)}　on ${cell.overlapPairs}`, nodes, edges, (node) => ({
        color: colors.get(node.keyword) || otherCategoryColor,
        title: `${node.fileName}（${node.keyword}）`,
        isQuery: node.rank === 0
    }));
}

/**
 * 見出しを付けた小さな図を作る関数。describeは、丸の色と、カーソルを当てたときに表示する名前を返す
 * @template {{ id: number | string, cx: number, cy: number, r: number }} T
 * @param {string} caption
 * @param {T[]} nodes
 * @param {{ x1: number, y1: number, x2: number, y2: number }[]} edges
 * @param {(node: T) => { color: string, title: string, isQuery?: boolean }} describe
 */
export function createGraphFigure(caption, nodes, edges, describe)
{
    const create = (name, attributes) => {
        const element = document.createElementNS("http://www.w3.org/2000/svg", name);
        Object.entries(attributes).forEach(([key, value]) => element.setAttribute(key, String(value)));
        return element;
    };
    const pad = 12;
    const left = Math.min(...nodes.map((node) => node.cx - node.r)) - pad;
    const top = Math.min(...nodes.map((node) => node.cy - node.r)) - pad;
    const right = Math.max(...nodes.map((node) => node.cx + node.r)) + pad;
    const bottom = Math.max(...nodes.map((node) => node.cy + node.r)) + pad;
    const svg = create("svg", { viewBox: `${left} ${top} ${right - left} ${bottom - top}`, role: "img", "aria-label": caption });
    svg.append(...edges.map(({ x1, y1, x2, y2 }) => create("line", { x1, y1, x2, y2 })));
    // クエリ文書は、ほかの文書に隠れないように最後に描く
    [...nodes].reverse().forEach((node) => {
        const { color, title: name, isQuery = false } = describe(node);
        const circle = create("circle", { cx: node.cx, cy: node.cy, r: node.r, fill: color, "data-id": node.id });
        circle.classList.toggle("is-query", isQuery);
        const title = create("title", {});
        title.textContent = name;
        circle.append(title);
        svg.append(circle);
    });
    const figure = createTextElement("figure", "compare-graph", "");
    figure.append(createTextElement("figcaption", "", caption), svg);
    return figure;
}

// ---- 類似貢献度の集まり方の比較 ----

function runConcentration()
{
    const { search } = getNetworkOption(getQueryInput());
    return runForTexts("単語の集まり方の比較", async (text, signal) => {
        /** @type {import("./types.js").ConcentrationResponse} */
        const response = await postJson("./api/concentration", {
            normalText: text.text,
            searchNum: search,
            ...(currentCollection ? { collection: currentCollection } : {}),
            ...(text.documentId ? { excludeDocument: text.documentId } : {})
        }, signal);
        return response;
    }, (outcomes) => showConcentration(outcomes, search));
}

/* 文章ごとの累積を平均する関数。上位の語数が単語の数を超えたところは、1とみなす */
export function averageCurves(curves)
{
    const length = Math.max(...curves.map((curve) => curve.length));
    return Array.from({ length }, (_, i) => average(curves.map((curve) => curve[i] ?? 1)));
}

/** @param {Outcome<import("./types.js").ConcentrationResponse>[]} outcomes */
function showConcentration(outcomes, search)
{
    const done = outcomes.filter((outcome) => outcome.result);
    const series = [
        { name: "研究の手法", color: "#1b64be", values: averageCurves(done.map(({ result }) => result.proposed)) },
        { name: "比較法", color: "#d9480f", values: averageCurves(done.map(({ result }) => result.baseline)) }
    ];
    const percent = (value) => `${(value * 100).toFixed(1)}%`;
    const valueAt = (values, rank) => values[Math.min(rank, values.length) - 1];
    const [proposed, baseline] = series;

    const summary = createTextElement("p", "compare-summary",
        `合計の半分に達するまでの単語の数は、研究の手法が${formatWords(getReach(proposed.values, 0.5))}、比較法が${formatWords(getReach(baseline.values, 0.5))}です。`);
    const note = createTextElement("p", "compare-note",
        `検索結果${search}件（入力した文章を含む）で単語ごとの割合を平均し、大きい順に足した値です${done.length > 1 ? `（${done.length}件の文章の平均）` : ""}。` +
        "研究の手法は、入力した文章と似ている理由になった割合（類似貢献度）を使います。比較法は、入力した文章を考えず、それぞれの文書の特徴になる単語の割合だけを使います。検索方法は、設定によらず論文と同じTF-IDFです。");
    const chart = document.createElement("div");
    chart.className = "concentration-chart";
    chart.innerHTML = renderConcentrationChart(series);
    bindConcentrationChart(chart, series);

    const reach = createTable("割合に達するまでの単語の数", ["割合", ...series.map(({ name }) => name)],
        reachLevels.map((level) => [`${level * 100}%`, ...series.map(({ values }) => formatWords(getReach(values, level)))]));
    const ranks = rankSamples.filter((rank) => rank <= baseline.values.length);
    const samples = createTable("上位の単語が占める割合", ["上位の語数", ...series.map(({ name }) => name)],
        ranks.map((rank) => [formatWords(rank), ...series.map(({ values }) => percent(valueAt(values, rank)))]));
    const tables = createTextElement("div", "compare-tables", "");
    tables.append(reach, samples);

    const list = document.createElement("details");
    list.append(
        createTextElement("summary", "", `文章ごとの値（${done.length}件）`),
        createTable("文章ごとの値", ["文章", "文書の数", "研究の手法で半分に達する語数", "比較法で半分に達する語数", "割合の大きい単語"],
            done.map(({ text, result }) => [
                text.name, result.documents, getReach(result.proposed, 0.5), getReach(result.baseline, 0.5),
                result.words.slice(0, 5).map(({ word, share }) => `${word}（${percent(share)}）`).join("、")
            ]))
    );
    const csv = createCsvButton("単語の集まり方の比較", () => [
        ["文章", "データ内の番号", "検索件数", "文書の数", "上位の語数", "研究の手法", "比較法"],
        ...done.flatMap(({ text, result }) => rankSamples
            .filter((rank) => rank <= result.baseline.length)
            .map((rank) => [
                text.name, text.documentId ?? "", Number(search), result.documents, rank,
                valueAt(result.proposed, rank), valueAt(result.baseline, rank)
            ]))
    ]);
    showSection("#concentration",
        createHeader("concentration-title", "単語の集まり方の比較", csv), summary, note, chart, tables, list);
}

export function setupComparison()
{
    /** @type {NodeListOf<HTMLInputElement>} */
    const sources = document.querySelectorAll('input[name="compare-source"]');
    const showDetail = () => {
        document.querySelectorAll(".compare-source-detail").forEach((detail) => {
            detail.hidden = detail.dataset.source !== getSource();
        });
    };
    sources.forEach((input) => input.addEventListener("change", showDetail));
    // 再読み込みで選択が復元されたときに、対応する入力欄を表示する
    showDetail();
    document.querySelector("#compare-reshuffle").addEventListener("click", () => {
        randomTexts = [];
        document.querySelector("#compare-reshuffle").hidden = true;
        setStatus("次に比べるときに、文章を選び直します。");
    });
    document.querySelector("#run-layout-comparison").addEventListener("click", runLayoutComparison);
    document.querySelector("#run-concentration").addEventListener("click", runConcentration);
    document.querySelector("#cancel-comparison").addEventListener("click", () => running?.abort());
}
