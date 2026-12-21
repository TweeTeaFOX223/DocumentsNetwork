// グラフの上の操作欄
import { applyCategorySaturation } from "./color.js";
import { boxColorControlId } from "./constants.js";
import { renderResultList } from "./documents.js";
import { find } from "./dom.js";
import { saveCurrentSvg, saveResultsCsv } from "./export.js";
import { applyGraphDisplayMode } from "./layout.js";
import { updateGraphOverlay } from "./overlay.js";
import { getSearchMatches, normalizeForSearch, updateGraphHighlight } from "./selection.js";
import { store } from "./store.js";

export function generateColorControl()
{
    const boxColorControl = document.querySelector(boxColorControlId);
    boxColorControl.innerHTML = `
        <div class="graph-toolbar">
            <div class="graph-search">
                <input type="search" id="graph-search" placeholder="検索結果の本文を検索" aria-label="検索結果の本文を検索" autocomplete="off">
                <span id="graph-search-count" class="graph-search-count" role="status"></span>
            </div>
            <div class="view-buttons">
                <button type="button" id="zoom-out" class="button" aria-label="縮小">−</button>
                <span id="view-zoom" class="view-zoom"></span>
                <button type="button" id="zoom-in" class="button" aria-label="拡大">＋</button>
                <button type="button" id="reset-network-view" class="button">全体表示</button>
            </div>
            <details id="view-settings" class="view-settings">
                <summary class="sub-button">表示設定</summary>
                <div class="view-settings-panel">
                    <fieldset class="option-group">
                        <legend class="form-heading">文書の表示位置</legend>
                        <label class="option-item"><input type="radio" name="display-mode" value="side" ${store.graphDisplayMode === "side" ? "checked" : ""}>右横に説明表示</label>
                        <label class="option-item"><input type="radio" name="display-mode" value="full" ${store.graphDisplayMode === "full" ? "checked" : ""}>画面横幅いっぱい</label>
                    </fieldset>
                    <fieldset class="option-group">
                        <legend class="form-heading">グラフ</legend>
                        <label class="option-item"><input type="checkbox" id="toggle-keyword-labels" ${store.isKeywordLabelVisible ? "checked" : ""}>説明語を表示</label>
                        <label class="option-item"><input type="checkbox" id="toggle-vertical-stretch" ${store.isVerticallyStretched ? "checked" : ""}>余白に合わせて縦に広げる</label>
                        <p class="option-note">評価の値と保存するSVGは、広げる前の配置のままです。</p>
                    </fieldset>
                    <fieldset class="option-group">
                        <legend class="form-heading">分類色の鮮やかさ</legend>
                        <div class="saturation-row">
                            <input id="category-saturation-slider" type="range" min="40" max="200" aria-label="分類色の鮮やかさ" value="${store.categorySaturationPercent}">
                            <span id="category-saturation-value">${store.categorySaturationPercent}%</span>
                        </div>
                        <p class="option-note">100%から変えると、色どうしを見分けにくくなることがあります。</p>
                    </fieldset>
                </div>
            </details>
            <button type="button" id="save-results-csv" class="button">結果をCSV保存</button>
            <button type="button" id="save-svg-view" class="button is-primary">グラフをSVG保存</button>
        </div>
    `;

    /** @param {string} selector */
    const get = (selector) => boxColorControl.querySelector(selector);
    const slider = find("#category-saturation-slider", HTMLInputElement);
    slider.addEventListener("input", () => {
        store.categorySaturationPercent = Number(slider.value);
        get("#category-saturation-value").textContent = `${store.categorySaturationPercent}%`;
        applyCategorySaturation();
        updateGraphHighlight();
    });
    const labelToggle = find("#toggle-keyword-labels", HTMLInputElement);
    labelToggle.addEventListener("change", () => {
        store.isKeywordLabelVisible = labelToggle.checked;
        updateGraphOverlay();
    });
    const stretchToggle = find("#toggle-vertical-stretch", HTMLInputElement);
    stretchToggle.addEventListener("change", () => {
        store.isVerticallyStretched = stretchToggle.checked;
        store.panZoom?.fit();
    });
    const search = find("#graph-search", HTMLInputElement);
    search.addEventListener("input", () => applySearch(search.value));
    get("#view-settings").addEventListener("keydown", (event) => {
        if (event.key !== "Escape") return;
        find("#view-settings", HTMLDetailsElement).open = false;
        get("#view-settings summary").focus();
    });
    /** @type {NodeListOf<HTMLInputElement>} */
    const displayModes = boxColorControl.querySelectorAll('input[name="display-mode"]');
    displayModes.forEach((radio) => {
        radio.addEventListener("change", () => applyGraphDisplayMode(radio.value));
    });
    get("#zoom-in").addEventListener("click", () => store.panZoom?.zoomBy(1.25));
    get("#zoom-out").addEventListener("click", () => store.panZoom?.zoomBy(0.8));
    get("#reset-network-view").addEventListener("click", () => store.panZoom?.fit());
    get("#save-svg-view").addEventListener("click", saveCurrentSvg);
    get("#save-results-csv").addEventListener("click", saveResultsCsv);
    updateViewCoordsText();
}

/* 検索欄の文字を含む文書を強調し、検索結果の一覧も絞り込む関数 */
function applySearch(text)
{
    store.searchText = normalizeForSearch(text.trim());
    store.selectedNodeId = null;
    store.highlightedKeyword = null;
    document.querySelector("#graph-search-count").textContent =
        store.searchText ? `${getSearchMatches().length}件` : "";
    renderResultList();
    if (store.searchText) store.selectDocTab("results");
    updateGraphHighlight();
}

export function updateViewCoordsText()
{
    const el = document.querySelector("#view-zoom");
    if (!el) return;
    const round = (value) => Math.round(value * 10) / 10;
    el.textContent = `${Math.round(store.viewCoordsState.scale * 100)}%`;
    el.title = `表示位置 x:${round(store.viewCoordsState.tx)} / y:${round(store.viewCoordsState.ty)}`;
}
