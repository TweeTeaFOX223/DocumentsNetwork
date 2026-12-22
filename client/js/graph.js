// ネットワーク図と凡例の生成
import { applyCategorySaturation, categoryPalette, otherCategoryColor, toSaturatedColor } from "./color.js";
import { boxCategoryId, boxDocumentDetailId, boxNetworkId } from "./constants.js";
import { generateDocumentDetail, highlightWord } from "./documents.js";
import { createTextElement, find } from "./dom.js";
import { fitGraphHeight, setGraphWorkspaceLocked } from "./layout.js";
import { setupTooltip } from "./overlay.js";
import { setupPanZoom } from "./pan-zoom.js";
import { renderWordWeights } from "./query.js";
import { activateNode, normalizeForSearch, toggleKeywordHighlight } from "./selection.js";
import { store } from "./store.js";

const legendInitialCount = 16;

/* 表示中のグラフ、凡例、文書の内容を消す関数 */
export function clearGraph()
{
    store.categories = [];
    for (const selector of [boxCategoryId, boxNetworkId, boxDocumentDetailId]) {
        document.querySelector(selector).replaceChildren();
    }
}

/* ネットワーク図の生成関数 */
export function generateComponents(knnDatas)
{
    // 実験ループ実行時も前回描画を確実に破棄してから再描画する
    clearGraph();
    store.documents.length = 0;
    store.graphEdges = knnDatas.edges;
    store.selectedNodeId = null;
    store.highlightedKeyword = null;
    store.searchText = "";
    find("#graph-search", HTMLInputElement).value = "";
    document.querySelector("#graph-search-count").textContent = "";
    store.topics = knnDatas.topics ?? [];
    store.shownTopic = null;
    store.queryWords = knnDatas.queryWords;
    renderWordWeights();
    generateCategories(knnDatas.nodes); // ノードの要素にカテゴリー情報が存在する
    fitGraphHeight();
    generateEdges(knnDatas.edges);
    generateNodes(knnDatas.nodes);
    applyCategorySaturation();
    setGraphWorkspaceLocked(false);
}

/* カテゴリーの生成関数 */
function generateCategories(attributeCategories)
{
    const boxCategory      = document.querySelector(boxCategoryId);
    const templateCategory = find("#template-category", HTMLTemplateElement);

    // カテゴリーデータの重複を削除
    store.categories = Array
                    .from(new Set(attributeCategories.map((attributeCategory) => attributeCategory.keyword)))
                    .map((keyword) => {
                        const duplicatedCategories = attributeCategories.filter((attributeCategory) => attributeCategory.keyword === keyword);
                        const category = duplicatedCategories[0];
                        return {
                            keyword: category.keyword,
                            total: Number(duplicatedCategories.length)
                        }})
                    .sort((a, b) => {return Number(b.total) - Number(a.total)})
                    .map((category, index) => ({
                        ...category,
                        color: categoryPalette[index] || otherCategoryColor
                    }));

    // 件数の多い順に凡例を追加
    const list = document.createElement("div");
    list.className = "legend-list";
    list.setAttribute("role", "group");
    list.setAttribute("aria-label", "説明語の凡例");
    store.categories.forEach((category, index) => {
        const item = document.importNode(templateCategory.content, true).querySelector("button");
        const dot = item.querySelector(".legend-dot");
        item.dataset.keyword = category.keyword;
        item.title = `「${category.keyword}」のノードだけを強調`;
        item.hidden = index >= legendInitialCount;
        item.querySelector(".legend-name").textContent = `${category.keyword}:${category.total}`;
        dot.setAttribute("data-base-color", category.color);
        dot.style.setProperty("--category-color", toSaturatedColor(category.color, store.categorySaturationPercent));
        item.addEventListener("click", () => toggleKeywordHighlight(category.keyword));
        list.appendChild(item);
    });

    const hiddenCount = store.categories.length - legendInitialCount;
    if (hiddenCount > 0) {
        const more = document.createElement("button");
        more.type = "button";
        more.className = "legend-more";
        more.textContent = `ほか${hiddenCount}分類を表示`;
        more.setAttribute("aria-expanded", "false");
        more.addEventListener("click", () => {
            const expand = more.getAttribute("aria-expanded") !== "true";
            [...list.querySelectorAll(".legend-item")]
                .slice(legendInitialCount)
                .forEach((item) => { item.hidden = !expand; });
            more.setAttribute("aria-expanded", String(expand));
            more.textContent = expand ? "折りたたむ" : `ほか${hiddenCount}分類を表示`;
        });
        list.appendChild(more);
    }
    boxCategory.appendChild(list);
}

/* エッジの生成関数 */
function generateEdges(attributesEdges)
{
    const boxNetwork = document.querySelector(boxNetworkId);

    // svg のテンプレートを参照
    const templateNetwork = find("#template-network", HTMLTemplateElement);
    const templateSVG = templateNetwork.content.querySelector("svg");
    const cloneSVG = document.importNode(templateSVG, true);
    const viewportGroup = document.createElementNS("http://www.w3.org/2000/svg", "g");
    viewportGroup.classList.add("network-viewport");
    cloneSVG.appendChild(viewportGroup);

    // 類似度は1に近い値に集中するため、値ではなく順位で4段階に分ける。同じ値は同じ段階にする
    const sortedSimilarities = attributesEdges.map((edge) => edge.similarity).sort((a, b) => a - b);
    const getEdgeLevel = (similarity) => {
        const lower = sortedSimilarities.findIndex((value) => value >= similarity);
        return Math.floor((lower / sortedSimilarities.length) * 4) + 1;
    };

    // エッジを追加するメソッド
    const addEdge = (attributeEdge) =>
    {
        // <line> を生成して属性を設定
        const edge = document.createElementNS("http://www.w3.org/2000/svg", "line");
        edge.setAttribute("x1", attributeEdge.x1);
        edge.setAttribute("y1", attributeEdge.y1);
        edge.setAttribute("x2", attributeEdge.x2);
        edge.setAttribute("y2", attributeEdge.y2);
        edge.setAttribute("data-base-y1", attributeEdge.y1);
        edge.setAttribute("data-base-y2", attributeEdge.y2);
        edge.classList.add(`edge-level-${getEdgeLevel(attributeEdge.similarity)}`);
        edge.setAttribute("data-source-id", attributeEdge.sourceId);
        edge.setAttribute("data-target-id", attributeEdge.targetId);
        edge.setAttribute("stroke", "#90a4ae");
        edge.setAttribute("stroke-opacity", "0.6");
        edge.setAttribute("stroke-width", "2");

        // ボックスの子要素に <line> を追加
        viewportGroup.appendChild(edge);
    };

    // ボックスにエッジを追加
    attributesEdges.forEach(attributeEdge =>
    {
        addEdge(attributeEdge);
    });

    boxNetwork.appendChild(cloneSVG);
}

/* ノードの生成関数 */
function generateNodes(attributeNodes)
{
    // エッジが描画された svg を参照
    const boxNetwork = document.querySelector(boxNetworkId);
    const boxSVG     = boxNetwork.querySelector("svg");
    const viewportGroup = boxSVG.querySelector("g.network-viewport");
    const queryId = attributeNodes[0].id;
    const colorByKeyword = new Map(store.categories.map((category) => [category.keyword, category.color]));

    // ノードを追加するメソッド
    const addNode = (attributeNode) =>
    {
        // 文書概要
        const docName    = attributeNode.fileName;
        const docKeyword = attributeNode.keyword;
        const docId      = attributeNode.id;
        const docText    = attributeNode.title;
        const docColor   = colorByKeyword.get(docKeyword);

        // 文書データに追加
        store.documents.push({
            id      : docId,
            name    : docName,
            keyword : docKeyword,
            color   : docColor,
            isQuery : docId === queryId,
            rank    : attributeNode.rank,
            querySimilarity: attributeNode.querySimilarity,
            contributions: attributeNode.contributions,
            topic   : attributeNode.topic ?? null,
            plain   : docText,
            searchable: normalizeForSearch(docText),
            text    : highlightWord(docText, store.categories)
        });

        // <circle> タグを複製して属性を追加
        const circle = document.createElementNS("http://www.w3.org/2000/svg", "circle");
        circle.setAttribute("cx", attributeNode.cx);
        circle.setAttribute("cy", attributeNode.cy);
        circle.setAttribute("r", attributeNode.r);
        circle.setAttribute("data-base-cy", attributeNode.cy);
        circle.setAttribute("data-base-r", attributeNode.r);
        circle.setAttribute("data-node-id", docId);
        circle.setAttribute("stroke", docId === queryId ? "#db2828" : "#243546");
        circle.setAttribute("stroke-width", docId === queryId ? "3" : "1");
        circle.setAttribute("vector-effect", "non-scaling-stroke");
        circle.setAttribute("data-base-color", docColor);
        circle.setAttribute("fill", toSaturatedColor(docColor, store.categorySaturationPercent));
        circle.addEventListener("click", () => activateNode(docId));
        circle.classList.add("circle");

        // ボックスの子要素に <circle> を追加
        viewportGroup.appendChild(circle);
    };

    // ボックスにノードを追加
    attributeNodes.forEach(attributeNode => {
        addNode(attributeNode);
    });

    generateDocumentDetail();
    boxNetwork.append(createTextElement("p", "graph-note", ""));
    setupPanZoom(boxNetwork, boxSVG, viewportGroup);
    setupTooltip(boxNetwork, boxSVG);
}
