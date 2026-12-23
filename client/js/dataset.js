// 検索対象のデータの概要
import { find } from "./dom.js";
import { setGenerationStatus } from "./generation.js";
import { renderSampleQueries } from "./query.js";
import { currentCollection } from "./store.js";

/* 読み込んだデータの概要と、検証の警告を表示する */
export async function renderDatasetInfo()
{
    const details = find("#dataset-info", HTMLDetailsElement);
    const query = currentCollection ? `?collection=${encodeURIComponent(currentCollection)}` : "";
    document.querySelector("#map-link")?.setAttribute("href", `./map.html${query}`);
    details.addEventListener("keydown", (event) => {
        if (event.key !== "Escape") return;
        details.open = false;
        details.querySelector("summary").focus();
    });
    let report;
    try {
        const response = await fetch(`./api/dataset${query}`);
        if (!response.ok) {
            const body = await response.json().catch(() => ({}));
            setGenerationStatus(body.error || "検索対象のデータを読み込めません。", true);
            if (currentCollection) {
                // 削除されたコレクションのURLを開いたときも、別のデータに切り替えられるようにする
                document.querySelector("#dataset-summary").textContent = "データ（見つかりません）";
                details.hidden = false;
                renderCollectionSelect();
                renderSamples();
            }
            return;
        }
        report = await response.json();
    } catch {
        return;
    }
    renderSampleQueries(currentCollection, report.latinText);
    renderCollectionSelect();
    renderSamples();
    const number = (n) => n.toLocaleString("ja-JP");
    const count = report.warnings.length;
    const summary = document.querySelector("#dataset-summary");
    summary.textContent = currentCollection
        ? `データ ${currentCollection} ${number(report.documents)}件`
        : `データ ${number(report.documents)}件`;
    if (count > 0) {
        const badge = document.createElement("span");
        badge.className = "dataset-warning-badge";
        badge.textContent = `警告${count}`;
        summary.after(badge);
    }
    summary.parentElement.setAttribute("aria-label",
        `検索対象のデータ：${currentCollection || "default"}、${number(report.documents)}件、警告${count > 0 ? `${count}種類` : "なし"}`);

    let wakachi = "内蔵の解析器で生成";
    if (!report.generated) {
        wakachi = report.agreement == null
            ? "wakachi.txt を使用"
            : `wakachi.txt を使用（内蔵の解析器との一致率 ${(report.agreement * 100).toFixed(1)}%）`;
    }
    const categoryText = report.categories.length === 0
        ? "なし（地図では名前から推定）"
        : `${report.categories.length}種類（${report.categories.slice(0, 5).map((c) => `${c.name} ${number(c.documents)}件`).join("、")}${report.categories.length > 5 ? "、ほか" : ""}）`;
    const facts = [
        ["形式", report.formatLabel],
        ["文書数", `${number(report.documents)}件`],
        ["単語の種類", `${number(report.vocabulary)}語（1文書あたり平均${report.averageWords.toFixed(1)}語）`],
        ["分かち書き", wakachi],
        ["分類", categoryText],
        ["読み込み時間", `${report.seconds.toFixed(2)}秒`],
    ];
    document.querySelector("#dataset-facts").replaceChildren(...facts.flatMap(([term, value]) => {
        const dt = document.createElement("dt");
        const dd = document.createElement("dd");
        dt.textContent = term;
        dd.textContent = value;
        return [dt, dd];
    }));

    const warnings = document.querySelector("#dataset-warnings");
    if (count === 0) {
        const ok = document.createElement("p");
        ok.textContent = "警告はありません。";
        warnings.replaceChildren(ok);
    } else {
        warnings.replaceChildren(...report.warnings.map((warning) => {
            const box = document.createElement("div");
            box.className = "dataset-warning";
            const message = document.createElement("div");
            message.textContent = warning.message;
            box.append(message);
            if (warning.examples.length > 0) {
                const list = document.createElement("ul");
                list.replaceChildren(...warning.examples.map((example) => {
                    const item = document.createElement("li");
                    item.textContent = example;
                    return item;
                }));
                const rest = warning.count - warning.examples.length;
                if (rest > 0) {
                    const item = document.createElement("li");
                    item.textContent = `ほか${number(rest)}${warning.unit}`;
                    list.append(item);
                }
                box.append(list);
            }
            return box;
        }));
    }
    details.hidden = false;
}

/* 検索対象を切り替える欄に、今あるコレクションを並べる */
async function renderCollectionSelect()
{
    let collections;
    try {
        const response = await fetch("./api/v1/collections");
        if (!response.ok) return;
        collections = await response.json();
    } catch {
        return;
    }
    const current = currentCollection || "default";
    const isMissing = !collections.some((collection) => collection.name === current);
    const select = find("#collection-select", HTMLSelectElement);
    select.replaceChildren(...collections.map((collection) => {
        const option = document.createElement("option");
        option.value = collection.name;
        const label = collection.readOnly ? `${collection.name}（起動時のデータ）` : collection.name;
        option.textContent = `${label} ${collection.documents.toLocaleString("ja-JP")}件`;
        option.selected = collection.name === current;
        return option;
    }));
    if (isMissing) {
        const option = document.createElement("option");
        option.textContent = `${current}（見つかりません）`;
        option.disabled = true;
        option.selected = true;
        select.prepend(option);
    }
    select.onchange = () => {
        const url = new URL(location.href);
        if (select.value === "default") url.searchParams.delete("collection");
        else url.searchParams.set("collection", select.value);
        location.href = url.href;
    };
    document.querySelector("#collection-row").hidden = false;
}

const SAMPLE_INTERVAL = 1000;

/* 起動時に取得している公開データの状態を表示する。取得が終わるまで、くり返し確かめる */
async function renderSamples()
{
    let samples;
    try {
        const response = await fetch("./api/samples");
        if (!response.ok) return;
        samples = await response.json();
    } catch {
        return;
    }
    const list = document.querySelector("#sample-list");
    document.querySelector("#sample-hint").hidden = samples.length > 0;
    list.hidden = samples.length === 0;
    if (samples.length === 0) return;

    const ready = samples.filter((sample) => sample.state === "ready").length;
    if (ready !== readySamples) {
        readySamples = ready;
        await renderCollectionSelect();
    }
    const heading = document.createElement("p");
    heading.textContent = "自動で取得する公開データ";
    const items = document.createElement("ul");
    items.replaceChildren(...samples.map((sample) => {
        const item = document.createElement("li");
        const link = document.createElement("a");
        link.href = sample.page;
        link.target = "_blank";
        link.rel = "noopener noreferrer";
        link.textContent = sample.title;
        const status = document.createElement("span");
        status.textContent = `：${sampleStatus(sample)}`;
        status.classList.toggle("is-failed", sample.state === "failed");
        const license = document.createElement("span");
        license.className = "sample-license";
        license.textContent = `ライセンス：${sample.license}`;
        item.append(link, status, license);
        return item;
    }));
    list.replaceChildren(heading, items);
    if (samples.some((sample) => sample.state !== "ready" && sample.state !== "failed")) {
        setTimeout(renderSamples, SAMPLE_INTERVAL);
    }
}

let readySamples = 0;

function sampleStatus(sample)
{
    switch (sample.state) {
    case "waiting": return "取得の順番を待っています";
    case "downloading": return `取得中 ${Math.min(100, Math.floor(sample.received / sample.bytes * 100))}%（約${Math.ceil(sample.bytes / 1e6)}MB）`;
    case "registering": return "登録中";
    case "ready": return `登録済み（検索対象の「${sample.name}」）`;
    default: return `登録できませんでした。${sample.message} アプリを起動し直すと、もう一度取得します。`;
    }
}
