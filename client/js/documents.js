// 文書の内容と一覧の表示
import { otherCategoryColor, toSaturatedColor } from "./color.js";
import { boxDocumentDetailId } from "./constants.js";
import { bindTabs, copyTextToClipboard, createTextElement, find } from "./dom.js";
import { setupDocRatioSplitter } from "./layout.js";
import { closeStackPopover } from "./overlay.js";
import { loadQuery, maxTrailLength, submitQuery } from "./query.js";
import { clearGraphHighlight, findDocument, getNeighbors, getSearchMatches, selectNode } from "./selection.js";
import { store } from "./store.js";

/* 文書内容に出現する説明語を配色する関数 */
function escapeHtmlText(text)
{
    return String(text || "")
        .replace(/&/g, "&amp;")
        .replace(/</g, "&lt;")
        .replace(/>/g, "&gt;")
        .replace(/"/g, "&quot;");
}

function escapeRegExp(text)
{
    return String(text || "").replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
}

export function highlightWord(docText, targets) {
    const sortedCategories = [...targets]
        .filter((category) => category && category.keyword)
        .sort((a, b) => Number(b.keyword.length) - Number(a.keyword.length));
    if (sortedCategories.length === 0) return escapeHtmlText(docText);

    const keywordToCategory = new Map();
    sortedCategories.forEach((category) => {
        const key = String(category.keyword).toLowerCase();
        if (!keywordToCategory.has(key)) keywordToCategory.set(key, category);
    });

    const combinedRegex = new RegExp(
        sortedCategories.map((category) => escapeRegExp(category.keyword)).join("|"),
        "gi"
    );

    let result = "";
    let lastIndex = 0;
    let match;
    while ((match = combinedRegex.exec(docText)) !== null) {
        const matchedText = match[0];
        const category = keywordToCategory.get(matchedText.toLowerCase());
        result += escapeHtmlText(docText.slice(lastIndex, match.index));
        if (category) {
            const saturatedColor = toSaturatedColor(category.color, store.categorySaturationPercent);
            result += `<span class="keyword-highlight" data-base-color="${category.color}" style="--category-color: ${saturatedColor}">${escapeHtmlText(matchedText)}</span>`;
        } else {
            result += escapeHtmlText(matchedText);
        }
        lastIndex = match.index + matchedText.length;
    }
    result += escapeHtmlText(docText.slice(lastIndex));
    return result;
}

function createDocumentPanelHeader(label, doc)
{
    const header = document.createElement("div");
    header.className = "doc-panel-header";

    const title = createTextElement("h3", "doc-panel-title", `${label}：${doc.name}`);
    title.classList.toggle("is-selected-document", !doc.isQuery);
    title.title = doc.name;

    const copyButton = document.createElement("button");
    copyButton.className = "button doc-copy-button";
    copyButton.type = "button";
    copyButton.title = "本文をコピー";
    copyButton.setAttribute("aria-label", "本文をコピー");
    copyButton.innerHTML = '<svg viewBox="0 0 16 16" width="14" height="14" aria-hidden="true"><path fill="none" stroke="currentColor" stroke-width="1.5" d="M5.5 5.5v-3h8v8h-3m-8-5h8v8h-8z"/></svg>';
    copyButton.addEventListener("click", async () => {
        const ok = await copyTextToClipboard(doc.plain);
        if (!ok) alert("コピーに失敗しました。");
    });

    header.append(title, copyButton);
    return header;
}

/* 文書の一覧を作る関数。クリックすると、その文書を選択する */
export function createDocumentList(items)
{
    const list = document.createElement("ul");
    list.className = "doc-list";
    items.forEach(({ doc, similarity, showRank, snippet }) => {
        const button = document.createElement("button");
        button.type = "button";
        button.className = "neighbor-item";
        button.title = doc.name;
        button.dataset.docId = doc.id;

        const dot = document.createElement("span");
        dot.className = "legend-dot";
        dot.setAttribute("data-base-color", doc.color);
        dot.style.setProperty("--category-color", toSaturatedColor(doc.color, store.categorySaturationPercent));
        if (showRank) button.append(createTextElement("span", "neighbor-rank", doc.rank || ""));
        if (store.topics.length > 1 && doc.topic) button.append(createTextElement("span", "topic-badge", `話題${doc.topic}`));
        button.append(
            dot,
            createTextElement("span", "neighbor-keyword", doc.isQuery ? "クエリ文書" : doc.keyword),
            createTextElement("span", "neighbor-text", snippet || doc.plain.trim().slice(0, 60)),
            createTextElement("span", "neighbor-similarity", similarity.toFixed(3))
        );
        button.addEventListener("click", () => {
            closeStackPopover();
            selectNode(doc.id);
            // 一覧が作り直されても、キーボード操作を続けられるように移す
            store.selectDocTab("text");
            document.querySelector("#doc-tab-text").focus({ preventScroll: true });
        });

        const item = document.createElement("li");
        item.appendChild(button);
        list.appendChild(item);
    });
    return list;
}

/* 類似度への貢献が大きい単語を棒グラフで表示する関数 */
function createContributionSection(doc)
{
    const colorByKeyword = new Map(store.categories.map((category) => [category.keyword, category.color]));
    const list = document.createElement("ul");
    list.className = "contribution-list";
    // 0.0%と表示される単語は理由にならないため、「ほかの単語」に含める
    const contributions = doc.contributions.filter(({ share }) => share >= 0.0005);
    const largest = contributions[0].share;
    contributions.forEach(({ word, share }) => {
        const bar = document.createElement("span");
        bar.className = "contribution-bar";
        bar.style.width = `${(share / largest) * 100}%`;
        const color = colorByKeyword.get(word);
        if (color && color !== otherCategoryColor) {
            bar.setAttribute("data-base-color", color);
            bar.style.setProperty("--category-color", toSaturatedColor(color, store.categorySaturationPercent));
        }
        const track = document.createElement("span");
        track.appendChild(bar);
        const wordLabel = createTextElement("span", "contribution-word", word);
        wordLabel.title = word;
        const item = document.createElement("li");
        item.append(wordLabel, track, createTextElement("span", "contribution-share", `${(share * 100).toFixed(1)}%`));
        list.appendChild(item);
    });

    const rest = 1 - contributions.reduce((sum, { share }) => sum + share, 0);
    const restText = rest >= 0.0005 ? `（ほかの単語は合計${(rest * 100).toFixed(1)}%）` : "";
    const fragment = document.createDocumentFragment();
    fragment.append(
        createTextElement("p", "doc-list-title", doc.isQuery ? "クエリ文書で重みの大きい単語" : "似ている理由になった単語"),
        list,
        createTextElement("p", "doc-list-note",
            `${!doc.isQuery ? "クエリ文書との類似度に占める割合"
                : store.networkOption.ranking === "TFIDF" ? "重みの2乗の合計に占める割合" : "重みの合計に占める割合"}${restText}`)
    );
    return fragment;
}

/* 選択した文書を、次のクエリ文書にするボタンを作る関数 */
function createSimilarSearchButton(doc)
{
    const button = createTextElement("button", "sub-button similar-search-button", "この文書に似た文書を探す");
    button.type = "button";
    button.addEventListener("click", () => {
        if (store.isGenerating) return;
        // 検索対象の文書のidは「データ内の順番 + 1」(1はクエリ文書)
        const next = { name: doc.name, text: doc.plain, documentId: doc.id - 1 };
        const trail = [...store.queryTrail, store.generatedQuery].slice(-maxTrailLength);
        loadQuery(next, trail);
        submitQuery();
        // 押したボタンは結果の更新で消えるため、結果の状態を示す場所の近くに移す
        document.querySelector("#query-text").focus({ preventScroll: true });
    });
    return button;
}

/* 話題の見出しを作る関数。話題を表す単語がなければ、番号だけにする */
function getTopicLabel(topic, number)
{
    return `話題${number}${topic.words.length > 0 ? `（${topic.words.join("・")}）` : ""}`;
}

/* 話題ごとに検索したときの、判定の説明と、一覧と図を話題で絞り込むボタンを作る関数 */
function createTopicFilter()
{
    if (store.topics.length === 0) return [];
    if (store.topics.length === 1) {
        return [createTextElement("p", "doc-list-note", "話題は1つと判定したため、文章を分けずに検索しました。")];
    }
    const group = createTextElement("div", "topic-filter", "");
    group.setAttribute("role", "group");
    group.setAttribute("aria-label", "話題での絞り込み");
    [null, ...store.topics.map((topic, index) => index + 1)].forEach((number) => {
        const label = number === null ? "すべて" : getTopicLabel(store.topics[number - 1], number);
        const button = createTextElement("button", "sub-button", label);
        button.type = "button";
        button.dataset.topic = String(number ?? "");
        button.setAttribute("aria-pressed", String(store.shownTopic === number));
        button.addEventListener("click", () => {
            store.shownTopic = number;
            renderResultList();
            clearGraphHighlight();
            if (store.searchText) document.querySelector("#graph-search-count").textContent = `${getSearchMatches().length}件`;
            // 一覧と一緒にボタンも作り直されるため、同じボタンに移す
            document.querySelector(`.topic-filter [data-topic="${number ?? ""}"]`).focus({ preventScroll: true });
        });
        group.append(button);
    });
    return [group];
}

/* 検索結果を、順位の順に並べる関数 */
export function renderResultList()
{
    const panel = document.querySelector("#doc-panel-results");
    if (!panel) return;
    const matches = getSearchMatches();
    // 検索した文字が一覧でも見えるように、その少し前から表示する
    const getSnippet = (doc) => {
        if (!store.searchText) return null;
        const index = doc.searchable.indexOf(store.searchText);
        if (index <= 10 || doc.searchable.length !== doc.plain.length) return null;
        return `…${doc.plain.slice(index - 4, index + 50)}`;
    };
    panel.replaceChildren(
        createTextElement("p", "doc-list-title", store.searchText
            ? `検索欄の文字を含む文書 ${matches.length}件`
            : `${matches.length}件（${store.topics.length < 2 ? "クエリ文書との類似度順"
                : store.shownTopic === null ? `${store.topics.length}個の話題の検索結果を交互に並べた順`
                    : `話題${store.shownTopic}の文章との類似度順`}）`),
        ...createTopicFilter(),
        createTextElement("p", "doc-list-note", "グラフのノードか、下の文書を選ぶと内容を表示します。グラフでは矢印キーでも選べます。"),
        createDocumentList(matches.map((doc) => ({
            doc, similarity: doc.querySimilarity, showRank: true, snippet: getSnippet(doc)
        })))
    );
    panel.scrollTop = 0;
}

/* 選択した文書の内容と、つながる文書を表示する関数 */
export function renderSelectedDocument(doc)
{
    const text = document.createElement("p");
    text.className = "doc-text";
    text.innerHTML = doc.text;
    const textPanel = document.querySelector("#doc-panel-text");
    textPanel.replaceChildren(
        createDocumentPanelHeader(doc.isQuery ? "クエリ文書" : "選択中", doc),
        createTextElement("p", "doc-rank", doc.isQuery
            ? "クエリ文書自身です"
            : `${doc.rank}位 ・ ${store.topics.length > 1 ? `話題${doc.topic}の文章` : "クエリ文書"}との類似度 ${doc.querySimilarity.toFixed(3)}`),
        ...(doc.isQuery ? [] : [createSimilarSearchButton(doc)]),
        createContributionSection(doc),
        text
    );
    textPanel.scrollTop = 0;

    const neighbors = getNeighbors(doc.id);
    const neighborPanel = document.querySelector("#doc-panel-neighbors");
    neighborPanel.replaceChildren(
        createTextElement("p", "doc-list-title", `選択中の文書につながる文書 ${neighbors.length}件`),
        createTextElement("p", "doc-list-note", "数字は類似貢献度の近さです。1に近いほど、同じ単語を理由にクエリ文書と似ています。"),
        createDocumentList(neighbors.map((neighbor) => ({
            doc: findDocument(neighbor.id), similarity: neighbor.similarity
        })))
    );
    neighborPanel.scrollTop = 0;
    document.querySelector("#doc-tab-neighbors").textContent = `つながる文書 ${neighbors.length}`;

    // 選択した文書を読みやすいように下の欄を広げる。境界線で変更した比率は維持する
    if (!store.isDocRatioChangedByUser) {
        document.querySelector(`${boxDocumentDetailId} .document-columns`)
            .style.setProperty("--doc-query-height", "27%");
    }
}

/* クエリ文書と検索結果を表示する関数 */
export function generateDocumentDetail()
{
    const boxDocumentDetail = document.querySelector(boxDocumentDetailId);
    const template = find("#template-document-detail", HTMLTemplateElement);
    boxDocumentDetail.replaceChildren(document.importNode(template.content, true));

    const queryDoc = store.documents.find((doc) => doc.isQuery);
    const queryPanel = boxDocumentDetail.querySelector("#template-query-document");
    queryPanel.prepend(createDocumentPanelHeader("クエリ文書", queryDoc));
    const queryText = queryPanel.querySelector(".doc-text");
    if (store.topics.length > 1) {
        queryText.replaceWith(...store.topics.flatMap((topic, index) => {
            const text = createTextElement("p", "doc-text", "");
            text.innerHTML = highlightWord(topic.text, store.categories);
            return [createTextElement("h4", "topic-title", getTopicLabel(topic, index + 1)), text];
        }));
    } else {
        queryText.innerHTML = queryDoc.text;
    }

    const selectTab = bindTabs([...boxDocumentDetail.querySelectorAll(".doc-tab")]);
    store.selectDocTab = (name) => selectTab(document.querySelector(`#doc-tab-${name}`));
    renderResultList();
    store.isDocRatioChangedByUser = false;
    setupDocRatioSplitter();
}
