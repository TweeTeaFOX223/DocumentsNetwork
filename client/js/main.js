// 検索結果の画面の初期設定。全部入り、元論文だけ、新規の3つのページで使う
import { renderRankings, restoreConditionsFromUrl } from "./conditions.js";
import { setupComparison } from "./compare.js";
import { boxFormId } from "./constants.js";
import { renderDatasetInfo } from "./dataset.js";
import { bindTabs } from "./dom.js";
import { setupExperiment, updateExperimentForm } from "./experiment.js";
import { handleFormSubmit } from "./generation.js";
import { setupGuides } from "./guide.js";
import { applyGraphDisplayMode, fitGraphHeight, setGraphWorkspaceLocked, setupGraphSplitters } from "./layout.js";
import { setupLogPanel } from "./log.js";
import { closeStackPopover } from "./overlay.js";
import { setupQueryForm } from "./query.js";
import { store } from "./store.js";
import { setupStudy } from "./study.js";
import { setupTrial } from "./trial.js";
import { generateColorControl } from "./toolbar.js";
import { setupUsability } from "./usability.js";

setupQueryForm();
document.querySelector(boxFormId).addEventListener("submit", handleFormSubmit);
bindTabs([...document.querySelectorAll(".tab-list .tab-button")]);
applyGraphDisplayMode("side");
generateColorControl();
setGraphWorkspaceLocked(true);
setupGraphSplitters();
setupGuides();
// タブの構成はページによって違うため、置いてある部品だけを設定する
const hasPart = (selector) => document.querySelector(selector) !== null;
if (hasPart("#run-layout-comparison")) setupComparison();
if (hasPart("#run-trial")) setupTrial();
if (hasPart("#run-study")) setupStudy();
if (hasPart("#usability-trial")) setupUsability();
setupExperiment();
renderDatasetInfo();
setupLogPanel();
fitGraphHeight();
window.addEventListener("resize", fitGraphHeight);
// 使える検索方法が分かると、実験の組み合わせの数も決まる
renderRankings().then(updateExperimentForm);
// 「戻る」「進む」と、開いているタブに別の検索条件のURLを貼り付けたとき
window.addEventListener("popstate", () => {
    if (store.isGenerating) location.reload();
    else restoreConditionsFromUrl();
});
restoreConditionsFromUrl();
// 表示設定と重なりの一覧は、ほかの場所を押すと閉じる
document.addEventListener("pointerdown", (event) => {
    const target = /** @type {Element} */ (event.target);
    for (const selector of ["#view-settings", "#dataset-info"]) {
        if (!target.closest(selector)) document.querySelector(selector).removeAttribute("open");
    }
    if (!target.closest(".stack-popover")) closeStackPopover();
});
