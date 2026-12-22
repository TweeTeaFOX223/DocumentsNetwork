// 文書の選択と強調
import { otherCategoryColor, temporaryCategoryColor, toSaturatedColor } from "./color.js";
import { boxCategoryId, boxDocumentDetailId, boxNetworkId } from "./constants.js";
import { renderSelectedDocument } from "./documents.js";
import { openStackPopover, updateGraphOverlay } from "./overlay.js";
import { store } from "./store.js";

export function findDocument(docId)
{
    return store.documents.find((doc) => doc.id === docId);
}

/* 指定した文書とエッジでつながる文書を、類似度の高い順に返す関数 */
export function getNeighbors(nodeId)
{
    return store.graphEdges
        .filter((edge) => edge.sourceId === nodeId || edge.targetId === nodeId)
        .map((edge) => ({
            id: edge.sourceId === nodeId ? edge.targetId : edge.sourceId,
            similarity: edge.similarity
        }))
        .sort((a, b) => b.similarity - a.similarity);
}

/* 全角・半角と大文字・小文字の違いを無視して比べるための変換 */
export function normalizeForSearch(text)
{
    return text.normalize("NFKC").toLowerCase();
}

/* 一覧に出す文書を返す関数。検索欄の文字と、選んだ話題で絞り込む。クエリ文書は除く */
export function getSearchMatches()
{
    return store.documents.filter((doc) => !doc.isQuery && doc.searchable.includes(store.searchText)
        && (store.shownTopic === null || doc.topic === store.shownTopic));
}

/* 強調する文書のidを返す関数。強調しないときはnullを返す。選択、凡例、検索と話題の順に優先する */
export function getActiveIds()
{
    let ids = [];
    if (store.selectedNodeId !== null) {
        ids = [store.selectedNodeId, ...getNeighbors(store.selectedNodeId).map((neighbor) => neighbor.id)];
    } else if (store.highlightedKeyword !== null) {
        ids = store.documents.filter((doc) => doc.keyword === store.highlightedKeyword).map((doc) => doc.id);
    } else if (store.searchText || store.shownTopic !== null) {
        ids = getSearchMatches().map((doc) => doc.id);
    }
    return ids.length > 0 ? new Set(ids) : null;
}

/* 色を割り当てていない分類を凡例で選んでいる間だけ、見分けられる色に変える関数 */
export function getDisplayColor(keyword, color)
{
    return keyword === store.highlightedKeyword && color === otherCategoryColor ? temporaryCategoryColor : color;
}

/* ノードを押したときの処理。重なっていれば一覧を表示し、重なっていなければ選択する */
export function activateNode(nodeId)
{
    if (store.nodeStacks.has(nodeId)) openStackPopover(nodeId);
    else selectNode(nodeId);
}

export function selectNode(nodeId)
{
    const doc = findDocument(nodeId);
    store.selectedNodeId = nodeId;
    store.highlightedKeyword = null;
    renderSelectedDocument(doc);
    if (!document.querySelector("#doc-panel-results").hidden) store.selectDocTab("text");
    updateGraphHighlight();
    store.panZoom?.reveal(nodeId);
    const stack = store.nodeStacks.get(nodeId);
    document.querySelector("#selection-announcement").textContent = [
        doc.isQuery ? "クエリ文書" : `${doc.rank}位、${doc.keyword}`,
        doc.name,
        `つながる文書${getNeighbors(nodeId).length}件`,
        ...(stack ? [`${stack.length}件が重なっています。Enterキーで一覧を表示します`] : [])
    ].join("、");
}

/* 選択中のノードから見て、指定した向きで最も近いノードを選択する関数。未選択ならクエリ文書を選ぶ */
export function selectNodeInDirection(viewportGroup, dx, dy)
{
    if (store.selectedNodeId === null) {
        selectNode(store.documents.find((doc) => doc.isQuery).id);
        return;
    }
    const nodes = [...viewportGroup.querySelectorAll("circle")].map((circle) => ({
        id: Number(circle.getAttribute("data-node-id")),
        x: Number(circle.getAttribute("cx")),
        y: Number(circle.getAttribute("cy"))
    }));
    const current = nodes.find((node) => node.id === store.selectedNodeId);
    let best = null;
    nodes.forEach((node) => {
        const along = (node.x - current.x) * dx + (node.y - current.y) * dy;
        const across = Math.abs((node.x - current.x) * dy) + Math.abs((node.y - current.y) * dx);
        // 指定した向きから左右60度までを候補にして、向きのずれが小さいものを優先する
        if (node.id === current.id || along <= 0 || across > along * 1.73) return;
        const score = along + across * 2;
        if (!best || score < best.score) best = { id: node.id, score };
    });
    if (best) selectNode(best.id);
}

export function toggleKeywordHighlight(keyword)
{
    store.highlightedKeyword = store.highlightedKeyword === keyword ? null : keyword;
    store.selectedNodeId = null;
    updateGraphHighlight();
}

export function clearGraphHighlight()
{
    store.selectedNodeId = null;
    store.highlightedKeyword = null;
    updateGraphHighlight();
}

/* 選択中のノードとつながる文書、または凡例や検索欄で選んだ文書のノードを強調する関数 */
export function updateGraphHighlight()
{
    const viewportGroup = document.querySelector(`${boxNetworkId} g.network-viewport`);
    if (!viewportGroup) return;

    const activeIds = getActiveIds();
    viewportGroup.classList.toggle("has-highlight", activeIds !== null);
    viewportGroup.querySelectorAll("circle").forEach((circle) => {
        const id = Number(circle.getAttribute("data-node-id"));
        const doc = findDocument(id);
        const color = getDisplayColor(doc.keyword, doc.color);
        circle.classList.toggle("is-active", Boolean(activeIds?.has(id)));
        circle.classList.toggle("is-selected", id === store.selectedNodeId);
        circle.style.fill = color === doc.color ? "" : color;
    });
    viewportGroup.querySelectorAll("line").forEach((line) => {
        const source = Number(line.getAttribute("data-source-id"));
        const target = Number(line.getAttribute("data-target-id"));
        const isActive = store.selectedNodeId !== null
            ? source === store.selectedNodeId || target === store.selectedNodeId
            : Boolean(activeIds?.has(source) && activeIds.has(target));
        line.classList.toggle("is-active", isActive);
    });
    document.querySelectorAll(`${boxCategoryId} .legend-item`).forEach((item) => {
        const dot = item.querySelector(".legend-dot");
        const color = getDisplayColor(item.dataset.keyword, dot.getAttribute("data-base-color"));
        item.setAttribute("aria-pressed", String(item.dataset.keyword === store.highlightedKeyword));
        dot.style.setProperty("--category-color", toSaturatedColor(color, store.categorySaturationPercent));
    });
    document.querySelectorAll(`${boxDocumentDetailId} .neighbor-item`).forEach((item) => {
        if (Number(item.dataset.docId) === store.selectedNodeId) item.setAttribute("aria-current", "true");
        else item.removeAttribute("aria-current");
    });
    updateGraphOverlay();
}
