// グラフのSVG保存と、検索結果のCSV保存
import { boxNetworkId, rankingLabelMap } from "./constants.js";
import { downloadFile, getNowTokyoFileStamp, toSafeFileName } from "./dom.js";
import { getGraphBounds } from "./pan-zoom.js";
import { findDocument } from "./selection.js";
import { store } from "./store.js";

let latestGeneratedGraphInfo = null;

export function buildCurrentGraphSvgSource()
{
    const svg = document.querySelector(`${boxNetworkId} svg`);
    if (!svg) return null;
    const viewportGroup = svg.querySelector("g.network-viewport");
    if (!viewportGroup) return null;

    const bounds = getGraphBounds(viewportGroup);
    if (!bounds) return null;
    const pad = 20;
    const exportWidth = Math.max(1, Math.ceil(bounds.width + pad * 2));
    const exportHeight = Math.max(1, Math.ceil(bounds.height + pad * 2));
    const viewBoxX = bounds.minX - pad;
    const viewBoxY = bounds.minY - pad;

    const exportSvg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
    exportSvg.setAttribute("xmlns", "http://www.w3.org/2000/svg");
    exportSvg.setAttribute("xmlns:xlink", "http://www.w3.org/1999/xlink");
    exportSvg.setAttribute("width", String(exportWidth));
    exportSvg.setAttribute("height", String(exportHeight));
    exportSvg.setAttribute("viewBox", `${viewBoxX} ${viewBoxY} ${exportWidth} ${exportHeight}`);
    const clonedViewport = /** @type {Element} */ (viewportGroup.cloneNode(true));
    clonedViewport.removeAttribute("transform");
    // 画面用の拡大・強調・縦の引き伸ばしは保存せず、評価の計算と同じ半径と座標で出力する
    clonedViewport.querySelectorAll("circle").forEach((circle) => {
        const doc = findDocument(Number(circle.getAttribute("data-node-id")));
        const title = document.createElementNS("http://www.w3.org/2000/svg", "title");
        title.textContent = `${doc.keyword} ${doc.id} ${doc.name} ${doc.plain}`;
        circle.appendChild(title);
        circle.setAttribute("r", circle.getAttribute("data-base-r"));
        circle.setAttribute("cy", circle.getAttribute("data-base-cy"));
        circle.removeAttribute("data-base-cy");
        circle.removeAttribute("style");
    });
    clonedViewport.querySelectorAll("line").forEach((line) => {
        ["y1", "y2"].forEach((name) => {
            line.setAttribute(name, line.getAttribute(`data-base-${name}`));
            line.removeAttribute(`data-base-${name}`);
        });
    });
    [clonedViewport, ...clonedViewport.querySelectorAll("[class]")].forEach((el) => el.removeAttribute("class"));
    exportSvg.appendChild(clonedViewport);
    return `<?xml version="1.0" encoding="UTF-8"?>\n${exportSvg.outerHTML}`;
}

export function saveCurrentSvg()
{
    const source = buildCurrentGraphSvgSource();
    if (!source) {
        alert("保存できるグラフがありません。");
        return;
    }
    downloadGraphFile(source, "image/svg+xml;charset=utf-8", "svg");
}

/* 表示中のグラフの設定を名前に付けて、ファイルを保存する関数 */
function downloadGraphFile(content, type, extension)
{
    const { fileName, visual, graph, search } = latestGeneratedGraphInfo;
    const name = [fileName, visual, graph, search].map(toSafeFileName).join("_");
    downloadFile(new Blob([content], { type }), `${name}_${getNowTokyoFileStamp()}.${extension}`);
}

/* CSVの1項目を作る関数。表計算ソフトが数式として実行しないように、記号で始まる文字列には'を付ける */
function toCsvField(value)
{
    let text = String(value);
    if (typeof value === "string" && /^[=+\-@＝＋－＠\t\r\n]/.test(text)) text = `'${text}`;
    return /[",\r\n]/.test(text) ? `"${text.replace(/"/g, '""')}"` : text;
}

/* 行の配列をCSVにする関数。先頭のBOMは、ExcelにUTF-8と判断させるために付ける */
export function toCsv(rows)
{
    return `\uFEFF${rows.map((row) => row.map(toCsvField).join(",")).join("\r\n")}\r\n`;
}

/* 検索結果の全件を、順位の順にCSVで保存する関数。検索欄での絞り込みには左右されない */
export function saveResultsCsv()
{
    const results = store.documents.filter((doc) => !doc.isQuery).sort((a, b) => a.rank - b.rank);
    if (results.length === 0) {
        alert("保存できる検索結果がありません。");
        return;
    }
    const hasTopics = store.topics.length > 0;
    const rows = [
        ["順位", ...(hasTopics ? ["話題"] : []), "文書名", "類似度", "説明語", "似ている理由になった単語"],
        ...results.map((doc) => [
            doc.rank,
            ...(hasTopics ? [doc.topic] : []),
            doc.name,
            Number(doc.querySimilarity.toFixed(6)),
            doc.keyword,
            doc.contributions
                .filter(({ share }) => share >= 0.0005)
                .map(({ word, share }) => `${word}(${(share * 100).toFixed(1)}%)`)
                .join("、")
        ])
    ];
    downloadGraphFile(toCsv(rows), "text/csv;charset=utf-8", "csv");
}

/* 表示中のグラフの設定を記録する関数。保存するファイルの名前に使う */
export function setLatestGraphInfo(query, option)
{
    store.generatedQuery = query;
    latestGeneratedGraphInfo = {
        fileName: query.name,
        visual: option.visual,
        graph: option.graph,
        search: `${option.search}件${getOptionSuffix(option)}`
    };
}

/* 保存するファイルの名前に付ける、論文外の条件 */
export function getOptionSuffix(option)
{
    return [
        option.removeOverlaps ? "_重なり除去" : "",
        option.keepAspect ? "_縦横比維持" : "",
        option.stableLayout ? "_形を安定" : "",
        option.distinctKeywords ? "_色の偏り減" : "",
        option.blendSimilarity ? "_通常の類似度も使用" : "",
        option.weightedEdges ? "_似ている線を短く" : "",
        option.splitTopics ? "_話題ごとに検索" : "",
        option.ranking === "TFIDF" ? "" : `_${rankingLabelMap[option.ranking]}`,
        Object.keys(option.weights).length > 0 ? "_重み変更" : ""
    ].join("");
}
