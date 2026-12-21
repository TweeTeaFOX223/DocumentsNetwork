// 画面の配置と境界線
import { boxColorControlId, boxDocumentDetailId, boxNetworkLayoutId, graphWorkspaceId } from "./constants.js";
import { store } from "./store.js";

let isGraphHeightChangedByUser = false;

/* 境界線をドラッグしたときの処理を設定する関数 */
function bindSplitter(splitter, isEnabled, onDrag)
{
    splitter.addEventListener("pointerdown", (event) => {
        if (event.button !== 0 || !isEnabled()) return;
        event.preventDefault();
        // 境界線の外に出ても、ボタンを離すまで動きを受け取る
        splitter.setPointerCapture(event.pointerId);
        splitter.classList.add("is-dragging");
    });
    splitter.addEventListener("pointermove", (event) => {
        if (splitter.hasPointerCapture(event.pointerId)) onDrag(event);
    });
    splitter.addEventListener("lostpointercapture", () => splitter.classList.remove("is-dragging"));
}

function isSideMode()
{
    return document.querySelector(boxNetworkLayoutId).classList.contains("mode-side");
}

/* グラフと文書の幅、グラフの高さを変える境界線を設定する関数 */
export function setupGraphSplitters()
{
    const layout = document.querySelector(boxNetworkLayoutId);
    bindSplitter(document.querySelector("#box-network-splitter"), isSideMode, (event) => {
        const rect = layout.getBoundingClientRect();
        const minimum = 420;
        const maximum = Math.max(minimum, rect.width - 260 - 14 - 20);
        const width = Math.max(minimum, Math.min(maximum, event.clientX - rect.left));
        layout.style.setProperty("--network-pane-width", `${width}px`);
    });
    bindSplitter(document.querySelector("#box-network-height-splitter"), () => true, (event) => {
        isGraphHeightChangedByUser = true;
        const minimum = 340;
        const maximum = Math.max(minimum, Math.floor(window.innerHeight * 0.9));
        const height = Math.round(event.clientY - layout.getBoundingClientRect().top);
        document.documentElement.style.setProperty(
            "--graph-area-height", `${Math.max(minimum, Math.min(maximum, height))}px`);
    });
}

/* クエリ文書と検索結果の高さの比率を変える境界線を設定する関数 */
export function setupDocRatioSplitter()
{
    const grid = document.querySelector(`${boxDocumentDetailId} .document-columns`);
    bindSplitter(grid.querySelector("#template-doc-splitter"), isSideMode, (event) => {
        store.isDocRatioChangedByUser = true;
        const rect = grid.getBoundingClientRect();
        const minimum = 90;
        const height = Math.max(minimum, Math.min(rect.height - minimum - 8, event.clientY - rect.top));
        grid.style.setProperty("--doc-query-height", `${(height / rect.height) * 100}%`);
    });
}

export function applyGraphDisplayMode(mode)
{
    const boxNetworkLayout = document.querySelector(boxNetworkLayoutId);
    if (!boxNetworkLayout) return;
    store.graphDisplayMode = mode === "full" ? "full" : "side";
    boxNetworkLayout.classList.remove("mode-side", "mode-full");
    boxNetworkLayout.classList.add(store.graphDisplayMode === "full" ? "mode-full" : "mode-side");
}

export function setGraphWorkspaceLocked(locked)
{
    document.querySelector(graphWorkspaceId).classList.toggle("is-locked", Boolean(locked));
    document.querySelector(boxColorControlId).inert = Boolean(locked);
}

/* 最初の画面にグラフ全体が収まる高さにする関数。境界線で変更した高さは維持する */
export function fitGraphHeight()
{
    if (isGraphHeightChangedByUser) return;
    const layout = document.querySelector(boxNetworkLayoutId);
    const top = layout.getBoundingClientRect().top + window.scrollY;
    const available = window.innerHeight - top - 30;
    const height = available >= 380 ? available : Math.max(380, window.innerHeight * 0.6);
    document.documentElement.style.setProperty("--graph-area-height", `${Math.round(height)}px`);
}
