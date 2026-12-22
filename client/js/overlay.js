// グラフに重ねる説明語、重なりの件数、文書の概要
import { toSaturatedColor } from "./color.js";
import { boxNetworkId } from "./constants.js";
import { createDocumentList } from "./documents.js";
import { createTextElement } from "./dom.js";
import { activateNode, findDocument, getActiveIds, getDisplayColor } from "./selection.js";
import { store } from "./store.js";

// 中心の距離がこの値(px)未満のノードは、重なっているものとしてまとめて扱う
const stackDistance = 6;
// グラフ上に説明語を表示する分類の最小ノード数と、説明語の枠の高さ(px)
const labelMinimumNodes = 3;
const labelHeight = 20;

/* 拡大率だけをかけた、画面上のノードの位置と半径を返す関数 */
function getScreenNodes(viewportGroup)
{
    const scale = store.viewCoordsState.scale;
    return [...viewportGroup.querySelectorAll("circle")].map((circle) => ({
        doc: findDocument(Number(circle.getAttribute("data-node-id"))),
        x: Number(circle.getAttribute("cx")) * scale,
        y: Number(circle.getAttribute("cy")) * scale,
        r: Number(circle.getAttribute("r")) * scale
    }));
}

/* 見分けられないほど近いノードをまとめる関数。順位の高い順に並べる */
function findNodeStacks(nodes)
{
    // 条件を満たすノードを1組でも含むグループどうしを、1つにまとめる
    const merge = (groups, isClose) => groups.reduce((merged, group) => {
        const close = merged.filter((other) => other.some((a) => group.some((b) => isClose(a, b))));
        return [...merged.filter((other) => !close.includes(other)), [...close.flat(), ...group]];
    }, []);
    const stacks = merge(nodes.map((node) => [node]), (a, b) => Math.hypot(a.x - b.x, a.y - b.y) < stackDistance)
        .filter((stack) => stack.length > 1);
    // 件数の表示どうしが重なる場合も、1つにまとめる
    return merge(stacks, (a, b) => Math.abs(a.x - b.x) < 20 && Math.abs(a.y - b.y) < 16)
        .map((stack) => stack.sort((a, b) => a.doc.rank - b.doc.rank));
}

/* 説明語を、その分類のノードの近くで、ほかのノードや説明語と重なりにくい位置に置く関数 */
function placeKeywordLabels(nodes)
{
    const context = document.createElement("canvas").getContext("2d");
    context.font = `700 13px ${getComputedStyle(document.body).fontFamily}`;
    const xs = nodes.map((node) => node.x);
    const ys = nodes.map((node) => node.y);
    const bounds = {
        left: Math.min(...xs) - 16,
        right: Math.max(...xs) + 16,
        top: Math.min(...ys) - 18,
        bottom: Math.max(...ys) + 18
    };
    // 凡例で選んだ説明語は、件数が少なくても必ず表示する
    const highlighted = store.categories.find((category) => category.keyword === store.highlightedKeyword);
    const targets = store.categories.filter((category) =>
        category !== highlighted && category.total >= labelMinimumNodes && store.isKeywordLabelVisible);
    if (highlighted) targets.unshift(highlighted);

    const labels = [];
    targets.forEach((category) => {
        const members = nodes.filter((node) => node.doc.keyword === category.keyword);
        // 離れた場所にも同じ分類があるため、平均ではなく最も密集した場所のノードを基準にする
        const getSpread = (node) => members.reduce(
            (sum, other) => sum + Math.min(120, Math.hypot(node.x - other.x, node.y - other.y)), 0);
        const anchor = members
            .map((node) => ({ node, spread: getSpread(node) }))
            .reduce((best, item) => item.spread < best.spread ? item : best).node;
        const width = Math.ceil(context.measureText(category.keyword).width) + 14;
        const halfWidth = width / 2;
        const halfHeight = labelHeight / 2;

        let best = null;
        for (let distance = 0; distance <= 110; distance += 10) {
            const steps = distance === 0 ? 1 : 16;
            for (let step = 0; step < steps; step += 1) {
                const cos = Math.cos((step / steps) * Math.PI * 2);
                const sin = Math.sin((step / steps) * Math.PI * 2);
                const x = anchor.x + cos * (distance === 0 ? 0 : distance + halfWidth * Math.abs(cos));
                const y = anchor.y + sin * distance;
                if (x - halfWidth < bounds.left || x + halfWidth > bounds.right) continue;
                if (y - halfHeight < bounds.top || y + halfHeight > bounds.bottom) continue;
                const isOverlapping = labels.some((label) =>
                    Math.abs(label.x - x) < (label.width + width) / 2 + 3 && Math.abs(label.y - y) < labelHeight + 3);
                if (isOverlapping) continue;

                let cost = distance * 0.5;
                let nearest = null;
                let nearestGap = Infinity;
                nodes.forEach((node) => {
                    const dx = Math.max(0, Math.abs(node.x - x) - halfWidth);
                    const dy = Math.max(0, Math.abs(node.y - y) - halfHeight);
                    const gap = Math.hypot(dx, dy);
                    if (gap < node.r) cost += node.doc.isQuery ? 80 : node.doc.keyword === category.keyword ? 20 : 30;
                    if (gap < nearestGap) {
                        nearestGap = gap;
                        nearest = node;
                    }
                });
                if (nearest.doc.keyword !== category.keyword) cost += 30;
                if (!best || cost < best.cost) best = { x, y, width, category, cost };
            }
        }
        if (best && (best.cost < 110 || category === highlighted)) labels.push(best);
    });
    return labels;
}

/* 説明語と重なりの件数を、グラフの上に描き直す関数 */
export function updateGraphOverlay()
{
    const viewportGroup = document.querySelector(`${boxNetworkId} g.network-viewport`);
    if (!viewportGroup) return;
    const svgNamespace = "http://www.w3.org/2000/svg";
    /** @type {Element | null} */
    let overlay = viewportGroup.parentNode.querySelector("g.network-overlay");
    if (!overlay) {
        overlay = document.createElementNS(svgNamespace, "g");
        overlay.classList.add("network-overlay");
        overlay.setAttribute("aria-hidden", "true");
        viewportGroup.after(overlay);
    }
    overlay.replaceChildren();

    const scale = store.viewCoordsState.scale;
    const activeIds = getActiveIds();
    const nodes = getScreenNodes(viewportGroup);
    // 中心を原点とする枠と文字を追加する。位置は positionGraphOverlay で決める
    const addBox = (className, { x, y, offsetX = 0, offsetY = 0, width, height, radius, text, isDim }) => {
        const group = document.createElementNS(svgNamespace, "g");
        group.classList.add(className);
        group.classList.toggle("is-dim", isDim);
        Object.assign(group.dataset, { x: x / scale, y: y / scale, offsetX, offsetY });
        const rect = document.createElementNS(svgNamespace, "rect");
        Object.entries({ x: -width / 2, y: -height / 2, width, height, rx: radius })
            .forEach(([name, value]) => rect.setAttribute(name, value));
        const label = document.createElementNS(svgNamespace, "text");
        label.textContent = text;
        group.append(rect, label);
        overlay.appendChild(group);
        return group;
    };

    placeKeywordLabels(nodes).forEach(({ x, y, width, category }) => {
        const group = addBox("keyword-label", {
            x, y, width, height: labelHeight, radius: 4, text: category.keyword,
            isDim: activeIds !== null
                && !nodes.some((node) => node.doc.keyword === category.keyword && activeIds.has(node.doc.id))
        });
        const color = getDisplayColor(category.keyword, category.color);
        group.style.setProperty("--category-color", toSaturatedColor(color, store.categorySaturationPercent));
    });

    store.nodeStacks = new Map();
    findNodeStacks(nodes).forEach((stack) => {
        const ids = stack.map((node) => node.doc.id);
        ids.forEach((id) => store.nodeStacks.set(id, ids));
        const [first] = stack;
        const text = String(ids.length);
        const badge = addBox("stack-badge", {
            x: first.x, y: first.y, offsetX: first.r + 3, offsetY: -first.r - 2,
            width: 9 + text.length * 6, height: 14, radius: 7, text,
            isDim: activeIds !== null && !ids.some((id) => activeIds.has(id))
        });
        badge.dataset.nodeId = ids[0];
        badge.addEventListener("click", () => activateNode(ids[0]));
    });
    positionGraphOverlay();

    document.querySelector(`${boxNetworkId} .graph-note`).textContent = [
        viewportGroup.querySelector("line.edge-level-4") 
            ? `線が濃く太い${store.networkOption?.weightedEdges ? "、または短い" : ""}ほど、2つの文書の${store.networkOption?.blendSimilarity ? "内容" : "類似貢献度"}が近い` : "",
        store.nodeStacks.size > 0 ? "黒い丸の数字は、重なっている文書の数" : ""
    ].filter(Boolean).join(" ／ ");
}

/* 表示位置の移動に合わせて、説明語と重なりの件数を動かす関数 */
export function positionGraphOverlay()
{
    const { tx, ty, scale } = store.viewCoordsState;
    document.querySelectorAll(`${boxNetworkId} g.network-overlay > g`).forEach((group) => {
        const x = Number(group.dataset.x) * scale + tx + Number(group.dataset.offsetX);
        const y = Number(group.dataset.y) * scale + ty + Number(group.dataset.offsetY);
        group.setAttribute("transform", `translate(${x}, ${y})`);
    });
}

/* グラフの枠の中で、ノードの近くに要素を置く関数 */
function placeNearNode(element, nodeId, gap)
{
    const box = document.querySelector(boxNetworkId);
    const circle = box.querySelector(`circle[data-node-id="${nodeId}"]`);
    const { tx, ty, scale } = store.viewCoordsState;
    const x = Number(circle.getAttribute("cx")) * scale + tx;
    const y = Number(circle.getAttribute("cy")) * scale + ty;
    const left = Math.max(4, Math.min(box.clientWidth - element.offsetWidth - 4, x + gap));
    const fitsBelow = y + gap + element.offsetHeight + 4 <= box.clientHeight;
    const top = fitsBelow ? y + gap : Math.max(4, y - gap - element.offsetHeight);
    element.style.left = `${left}px`;
    element.style.top = `${top}px`;
}

export function hideTooltip()
{
    document.querySelector(`${boxNetworkId} .graph-tooltip`)?.remove();
}

/* ノードにカーソルを合わせたときに、文書の概要を表示する関数 */
export function setupTooltip(boxNetwork, boxSVG)
{
    boxSVG.addEventListener("mouseover", (event) => {
        hideTooltip();
        const target = event.target.closest("[data-node-id]");
        if (!target || event.buttons !== 0 || boxNetwork.querySelector(".stack-popover")) return;
        const doc = findDocument(Number(target.dataset.nodeId));
        const body = doc.plain.trim();
        const tooltip = createTextElement("div", "graph-tooltip", "");
        tooltip.append(
            createTextElement("div", "graph-tooltip-title", doc.isQuery
                ? "クエリ文書"
                : `${store.topics.length > 1 ? `話題${doc.topic} ・ ` : ""}${doc.keyword} ・ ${doc.rank}位 ・ 類似度 ${doc.querySimilarity.toFixed(3)}`),
            createTextElement("div", "", body.length > 60 ? `${body.slice(0, 60)}…` : body)
        );
        const stack = store.nodeStacks.get(doc.id);
        if (stack) tooltip.append(createTextElement("div", "graph-tooltip-title", `${stack.length}件が重なっています。クリックで一覧を表示`));
        boxNetwork.appendChild(tooltip);
        placeNearNode(tooltip, doc.id, 14);
    });
    boxSVG.addEventListener("mouseleave", hideTooltip);
}

export function closeStackPopover()
{
    document.querySelector(`${boxNetworkId} .stack-popover`)?.remove();
}

/* 重なっている文書の一覧を表示する関数 */
export function openStackPopover(nodeId)
{
    hideTooltip();
    closeStackPopover();
    const ids = store.nodeStacks.get(nodeId);
    const popover = createTextElement("div", "stack-popover", "");
    popover.setAttribute("role", "group");
    popover.setAttribute("aria-label", "重なっている文書");
    popover.append(
        createTextElement("p", "doc-list-title", `重なっている文書 ${ids.length}件`),
        createDocumentList(ids.map(findDocument).map((doc) => ({
            doc, similarity: doc.querySimilarity, showRank: true
        })))
    );
    popover.addEventListener("keydown", (event) => {
        const buttons = [...popover.querySelectorAll("button")];
        const index = buttons.indexOf(document.activeElement);
        if (event.key === "Escape") {
            closeStackPopover();
            document.querySelector(`${boxNetworkId} .network-svg`).focus();
        } else if (event.key === "ArrowDown") {
            buttons[Math.min(buttons.length - 1, index + 1)].focus();
        } else if (event.key === "ArrowUp") {
            buttons[Math.max(0, index - 1)].focus();
        } else {
            return;
        }
        event.preventDefault();
    });
    document.querySelector(boxNetworkId).appendChild(popover);
    placeNearNode(popover, nodeId, 12);
    popover.querySelector("button").focus({ preventScroll: true });
}
