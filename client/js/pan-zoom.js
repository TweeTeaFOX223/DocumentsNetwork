// グラフの移動と拡大・縮小
import { closeStackPopover, hideTooltip, openStackPopover, positionGraphOverlay, updateGraphOverlay } from "./overlay.js";
import { clearGraphHighlight, selectNodeInDirection } from "./selection.js";
import { store } from "./store.js";
import { updateViewCoordsText } from "./toolbar.js";

let detachPanZoomHandlers = null;

// 画面上のノードの最小半径(px)。縮小表示でも見えるようにする
const minNodeScreenRadius = 5;
// グラフの余白を使うために、縦方向に広げる倍率の上限
const maxVerticalStretch = 2;

/* 縦に広げる前の座標で、グラフ全体の範囲を返す関数 */
export function getGraphBounds(viewportGroup)
{
    let minX = Number.POSITIVE_INFINITY;
    let minY = Number.POSITIVE_INFINITY;
    let maxX = Number.NEGATIVE_INFINITY;
    let maxY = Number.NEGATIVE_INFINITY;

    const includePoint = (x, y) => {
        if (!Number.isFinite(x) || !Number.isFinite(y)) return;
        minX = Math.min(minX, x);
        minY = Math.min(minY, y);
        maxX = Math.max(maxX, x);
        maxY = Math.max(maxY, y);
    };

    viewportGroup.querySelectorAll("line").forEach((line) => {
        includePoint(Number(line.getAttribute("x1")), Number(line.getAttribute("data-base-y1")));
        includePoint(Number(line.getAttribute("x2")), Number(line.getAttribute("data-base-y2")));
    });
    viewportGroup.querySelectorAll("circle").forEach((circle) => {
        const cx = Number(circle.getAttribute("cx"));
        const cy = Number(circle.getAttribute("data-base-cy"));
        const r = Number(circle.getAttribute("data-base-r")) || 0;
        includePoint(cx - r, cy - r);
        includePoint(cx + r, cy + r);
    });

    if (!Number.isFinite(minX) || !Number.isFinite(minY) || !Number.isFinite(maxX) || !Number.isFinite(maxY)) {
        return null;
    }
    const width = Math.max(1, maxX - minX);
    const height = Math.max(1, maxY - minY);
    return { minX, minY, maxX, maxY, width, height };
}

/* ノードの縦の位置を、指定した倍率で広げる関数 */
function applyVerticalStretch(viewportGroup, factor)
{
    viewportGroup.querySelectorAll("circle").forEach((circle) => {
        circle.setAttribute("cy", Number(circle.getAttribute("data-base-cy")) * factor);
    });
    viewportGroup.querySelectorAll("line").forEach((line) => {
        line.setAttribute("y1", Number(line.getAttribute("data-base-y1")) * factor);
        line.setAttribute("y2", Number(line.getAttribute("data-base-y2")) * factor);
    });
}

/* 縮小表示でも見えるように、ノードの表示上の半径を調整する関数 */
function updateNodeScreenSizes(viewportGroup, scale)
{
    const circles = [...viewportGroup.querySelectorAll("circle")];
    const smallest = Math.min(...circles.map((circle) => Number(circle.getAttribute("data-base-r"))));
    const factor = Math.max(1, minNodeScreenRadius / (smallest * scale));
    circles.forEach((circle) => {
        circle.setAttribute("r", Number(circle.getAttribute("data-base-r")) * factor);
    });
}

export function setupPanZoom(boxNetwork, boxSVG, viewportGroup)
{
    if (typeof detachPanZoomHandlers === "function") {
        detachPanZoomHandlers();
        detachPanZoomHandlers = null;
    }
    store.panZoom = null;
    if (!boxNetwork || !boxSVG || !viewportGroup) return;

    const state = {
        scale: 1,
        tx: 0,
        ty: 0,
        fitted: true, // 全体表示のまま、利用者が動かしていない状態
        dragging: false,
        moved: 0,
        lastX: 0,
        lastY: 0
    };

    const applyTransform = () => {
        viewportGroup.setAttribute("transform", `translate(${state.tx}, ${state.ty}) scale(${state.scale})`);
        updateNodeScreenSizes(viewportGroup, state.scale);
        store.viewCoordsState = { tx: state.tx, ty: state.ty, scale: state.scale };
        updateViewCoordsText();
        positionGraphOverlay();
        hideTooltip();
        closeStackPopover();
    };
    // 拡大率が変わると、重なりと説明語を置ける場所も変わる。操作が止まってから計算し直す
    let overlayTimer = 0;
    const scheduleOverlayUpdate = () => {
        clearTimeout(overlayTimer);
        overlayTimer = setTimeout(updateGraphOverlay, 120);
    };
    const fitGraphInView = () => {
        state.fitted = true;
        const bounds = getGraphBounds(viewportGroup);
        const rect = boxSVG.getBoundingClientRect();
        if (!bounds || rect.width <= 0 || rect.height <= 0) {
            state.scale = 1;
            state.tx = 0;
            state.ty = 0;
            applyTransform();
            return;
        }
        const pad = 24;
        const scaleX = (rect.width - pad * 2) / bounds.width;
        const stretch = store.isVerticallyStretched
            ? Math.max(1, Math.min(maxVerticalStretch, (rect.height - pad * 2) / (bounds.height * scaleX)))
            : 1;
        applyVerticalStretch(viewportGroup, stretch);
        const height = bounds.height * stretch;
        const scaleY = (rect.height - pad * 2) / height;
        const nextScale = Math.max(0.05, Math.min(8, Math.min(scaleX, scaleY)));
        state.scale = nextScale;
        state.tx = pad + (rect.width - pad * 2 - bounds.width * nextScale) / 2 - bounds.minX * nextScale;
        state.ty = pad + (rect.height - pad * 2 - height * nextScale) / 2 - bounds.minY * stretch * nextScale;
        applyTransform();
        updateGraphOverlay();
    };
    fitGraphInView();
    // 枠の大きさが変わったとき、全体表示のままなら合わせ直す
    const resizeObserver = new ResizeObserver(() => {
        if (state.fitted) fitGraphInView();
    });
    resizeObserver.observe(boxSVG);

    // 指定した位置を動かさずに拡大・縮小する
    const zoomAt = (factor, x, y) => {
        const nextScale = Math.min(8, Math.max(0.2, state.scale * factor));
        if (nextScale === state.scale) return;

        const worldX = (x - state.tx) / state.scale;
        const worldY = (y - state.ty) / state.scale;
        state.fitted = false;
        state.scale = nextScale;
        state.tx = x - worldX * state.scale;
        state.ty = y - worldY * state.scale;
        applyTransform();
        scheduleOverlayUpdate();
    };
    // ノードが表示範囲の外にあるときだけ、見える位置まで動かす
    const reveal = (nodeId) => {
        const circle = viewportGroup.querySelector(`circle[data-node-id="${nodeId}"]`);
        if (!circle) return;
        const radius = Number(circle.getAttribute("r")) * state.scale;
        const margin = 20 + radius * 2; // 選択中のノードは約2倍の大きさで表示する
        const rect = boxSVG.getBoundingClientRect();
        const x = Number(circle.getAttribute("cx")) * state.scale + state.tx;
        const y = Number(circle.getAttribute("cy")) * state.scale + state.ty;
        const dx = Math.max(margin, Math.min(rect.width - margin, x)) - x;
        const dy = Math.max(margin, Math.min(rect.height - margin, y)) - y;
        if (dx === 0 && dy === 0) return;
        state.fitted = false;
        state.tx += dx;
        state.ty += dy;
        applyTransform();
    };
    store.panZoom = {
        fit: fitGraphInView,
        zoomBy: (factor) => {
            const rect = boxSVG.getBoundingClientRect();
            zoomAt(factor, rect.width / 2, rect.height / 2);
        },
        reveal
    };

    const onWheel = (event) => {
        event.preventDefault();
        const rect = boxSVG.getBoundingClientRect();
        zoomAt(event.deltaY < 0 ? 1.1 : 0.9, event.clientX - rect.left, event.clientY - rect.top);
    };

    const onKeyDown = (event) => {
        if (event.ctrlKey || event.metaKey || event.altKey) return;
        const direction = {
            ArrowRight: [1, 0], ArrowLeft: [-1, 0], ArrowDown: [0, 1], ArrowUp: [0, -1]
        }[event.key];
        if (direction) selectNodeInDirection(viewportGroup, ...direction);
        else if (event.key === "+" || event.key === ";") store.panZoom.zoomBy(1.25);
        else if (event.key === "-") store.panZoom.zoomBy(0.8);
        else if (event.key === "0") store.panZoom.fit();
        else if (event.key === "Enter" && store.nodeStacks.has(store.selectedNodeId)) openStackPopover(store.selectedNodeId);
        else if (event.key === "Escape") {
            hideTooltip();
            clearGraphHighlight();
        }
        else return;
        event.preventDefault();
    };
    boxSVG.setAttribute("tabindex", "0");
    boxSVG.setAttribute("role", "application");
    boxSVG.setAttribute(
        "aria-label",
        "ネットワーク図。矢印キーで隣のノードを選択、Enterで重なった文書の一覧、プラスとマイナスで拡大・縮小、0で全体表示、Escapeで選択を解除します。"
    );

    const onMouseDown = (event) => {
        if (event.button !== 0) return;
        state.moved = 0;
        if (event.target.closest("[data-node-id]")) return;
        state.dragging = true;
        state.lastX = event.clientX;
        state.lastY = event.clientY;
        boxSVG.classList.add("is-panning");
    };

    const onMouseMove = (event) => {
        if (!state.dragging) return;
        state.fitted = false;
        state.moved += Math.abs(event.clientX - state.lastX) + Math.abs(event.clientY - state.lastY);
        state.tx += event.clientX - state.lastX;
        state.ty += event.clientY - state.lastY;
        state.lastX = event.clientX;
        state.lastY = event.clientY;
        applyTransform();
    };

    const stopDrag = () => {
        if (!state.dragging) return;
        state.dragging = false;
        boxSVG.classList.remove("is-panning");
    };

    // 何もない場所のクリックで強調を解除する。ドラッグで移動したときは解除しない
    const onClick = (event) => {
        if (event.target.closest("[data-node-id]") || state.moved > 4) return;
        clearGraphHighlight();
    };

    boxSVG.addEventListener("click", onClick);
    boxSVG.addEventListener("keydown", onKeyDown);
    boxSVG.addEventListener("wheel", onWheel, { passive: false });
    boxSVG.addEventListener("mousedown", onMouseDown);
    window.addEventListener("mousemove", onMouseMove);
    window.addEventListener("mouseup", stopDrag);
    boxNetwork.addEventListener("mouseleave", stopDrag);

    detachPanZoomHandlers = () => {
        clearTimeout(overlayTimer);
        resizeObserver.disconnect();
        boxSVG.removeEventListener("click", onClick);
        boxSVG.removeEventListener("keydown", onKeyDown);
        boxSVG.removeEventListener("wheel", onWheel);
        boxSVG.removeEventListener("mousedown", onMouseDown);
        window.removeEventListener("mousemove", onMouseMove);
        window.removeEventListener("mouseup", stopDrag);
        boxNetwork.removeEventListener("mouseleave", stopDrag);
        boxSVG.classList.remove("is-panning");
    };
}
