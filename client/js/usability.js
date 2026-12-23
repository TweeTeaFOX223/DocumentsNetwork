// 「人による比較」タブ。同じ検索結果を3つの画面で使い比べ、正答率と時間を記録する
import { postJson } from "./api.js";
import { categoryPalette, otherCategoryColor } from "./color.js";
import { createCsvButton, createHeader, createTable } from "./compare.js";
import { highlightWord } from "./documents.js";
import { createTextElement, find } from "./dom.js";
import { currentCollection } from "./store.js";
import { buildSteps, collect, conditions, getName, getOrder, grade, kinds, minParticipants, pickCount, summarize } from "./usability-plan.js";

/** @typedef {import("./types.js").TaskQuestion} Question */
/** @typedef {import("./types.js").UsabilitySession} Session */

const storageKey = "documents-network-usability";
const limitSeconds = 180;
const trialDocuments = 100;
// お試しの問題は、本番と練習(最大18問)と重ならないように、後ろの番号から選ぶ
const trialOffset = 20;
const collectionName = currentCollection ?? "default";
const stateLabels = { answered: "回答", skipped: "わからない", timeout: "時間切れ" };
const introductions = {
    list: "検索結果を、入力した文章に似ている順に並べた一覧です。文書を選ぶと、右側に本文を表示します。",
    colored: "検索結果を、入力した文章に似ている順に並べた一覧です。色と単語は、入力した文章と似ている理由を表します。「似た文書」を押すと、その文書に似た10件だけを表示します。",
    figure: "丸の1つ1つが検索結果の文書です。色は、入力した文章と似ている理由の単語を表します。似ている文書同士を線で結んでいます。丸にカーソルを当てると本文の冒頭を、選ぶと右側に本文を表示します。"
};

/** @type {{ session: Session, steps: any[], index: number, questions: Record<string, Question[]>, finishQuestion: ((state: string) => void) | null } | null} */
let current = null;
let isPreparing = false;

// ---- 記録の保存 ----

/** @returns {Session[]} */
function loadSessions()
{
    try {
        const saved = JSON.parse(localStorage.getItem(storageKey) ?? "[]");
        return Array.isArray(saved) ? saved : [];
    } catch {
        return [];
    }
}

/* 記録を保存し、保存できたかどうかを返す関数 */
function saveSessions(sessions)
{
    try {
        localStorage.setItem(storageKey, JSON.stringify(sessions));
        return true;
    } catch {
        return false;
    }
}

function saveCurrent()
{
    const { session } = current;
    const others = loadSessions().filter(({ id }) => id !== session.id);
    if (!saveSessions([...others, session])) {
        setStatus("ブラウザに記録を保存できません。プライベートウィンドウを使っていないか、空き容量があるかを確認してください。", true);
    }
}

function setStatus(text, isError = false)
{
    const status = document.querySelector("#usability-status");
    status.textContent = text;
    status.classList.toggle("is-error", isError);
}

// ---- 準備 ----

function readInteger(selector, name, min, max)
{
    const value = Number(find(selector, HTMLInputElement).value);
    if (!Number.isInteger(value) || value < min || value > max) throw new Error(`${name}は、${min}から${max}までの整数にしてください。`);
    return value;
}

async function start(isTrial)
{
    if (isPreparing) return;
    isPreparing = true;
    const buttons = ["#usability-trial", "#usability-start"].map((selector) => find(selector, HTMLButtonElement));
    buttons.forEach((button) => { button.disabled = true; });
    try {
        const participant = isTrial ? null : readInteger("#usability-participant", "参加者番号", 1, 999);
        const count = isTrial ? 1 : readInteger("#usability-count", "問題数", 1, 5);
        const seed = isTrial ? 1 : readInteger("#usability-seed", "乱数の種", 0, 4294967295);
        const documents = isTrial ? trialDocuments : Number(find("#usability-documents", HTMLSelectElement).value);
        const isUsed = loadSessions().some((session) => !session.isTrial && session.isFinished
            && session.participant === participant && session.collection === collectionName);
        if (!isTrial && isUsed) throw new Error(`参加者番号${participant}の記録は、すでにあります。別の番号にしてください。`);

        setStatus("問題を準備しています…");
        const { questions, reasons } = await prepare({ seed, documents, count: isTrial ? 3 : 3 * count + 3, offset: isTrial ? trialOffset : 0 });
        const used = kinds.map(({ code }) => code).filter((code) => questions[code]);
        if (used.length === 0) throw new Error(reasons[0]);
        const order = getOrder(participant ?? 1 + Math.floor(Math.random() * 6));
        current = {
            session: {
                id: `${Date.now()}-${Math.random().toString(36).slice(2, 8)}`,
                startedAt: new Date().toISOString(),
                isFinished: false, isTrial, participant, collection: collectionName, seed, count, documents,
                answers: [], ratings: [], preference: "", comment: ""
            },
            steps: buildSteps({ order, kinds: used, count, hasPractice: !isTrial }),
            index: 0, questions, finishQuestion: null
        };
        setStatus(reasons.length > 0 ? `一部の課題を省きます。${reasons[0]}` : "");
        find("#usability-dialog", HTMLDialogElement).showModal();
        showStep();
    } catch (error) {
        setStatus(error.message, true);
    } finally {
        isPreparing = false;
        buttons.forEach((button) => { button.disabled = false; });
    }
}

/* 使う問題をすべて先に作る関数。分類のないデータなどで作れない課題は、理由を添えて省く */
async function prepare({ seed, documents, count, offset })
{
    /** @type {Record<string, Question[]>} */
    const questions = {};
    const reasons = [];
    await Promise.all(kinds.map(async ({ code, name }) => {
        try {
            const body = { collection: currentCollection ?? undefined, kind: code, seed, offset, count, documents };
            questions[code] = (await postJson("./api/task", body)).questions;
        } catch (error) {
            reasons.push(`「${name}」：${error.message}`);
        }
    }));
    return { questions, reasons };
}

// ---- 進行 ----

function showStep()
{
    const step = current.steps[current.index];
    const titles = { intro: "画面の説明", rating: "画面の評価", final: "最後の質問" };
    const questions = current.steps.filter(({ type, isPractice }) => type === "question" && !isPractice);
    const isCounted = step.type === "question" && !step.isPractice;
    document.querySelector("#usability-title").textContent = step.type === "question"
        ? `${step.isPractice ? "練習" : "問題"}（${getName(conditions, step.condition)}）`
        : titles[step.type];
    document.querySelector("#usability-progress").textContent = isCounted ? `${questions.indexOf(step) + 1}/${questions.length}問` : "";
    ({ intro: showIntro, question: showReady, rating: showRating, final: showFinal })[step.type](step);
}

function goNext()
{
    current.index += 1;
    showStep();
}

function setBody(...children)
{
    const body = document.querySelector("#usability-body");
    body.replaceChildren(...children);
    body.scrollTop = 0;
}

function createButton(text, className, onClick)
{
    const button = createTextElement("button", className, text);
    button.type = "button";
    button.addEventListener("click", onClick);
    return button;
}

/* 中央に置く、説明や質問の枠を表示する関数 */
function showCard(...children)
{
    const card = createTextElement("div", "usability-card", "");
    card.append(...children);
    setBody(card);
    card.querySelector("button, input")?.focus();
}

function showIntro({ condition, block })
{
    const hasPractice = current.steps[current.index + 1].isPractice;
    showCard(
        createTextElement("h3", "", `${block + 1}つ目の画面：${getName(conditions, condition)}`),
        createTextElement("p", "", introductions[condition]),
        createTextElement("p", "", hasPractice ? "最初に練習を1問行います。練習は記録しません。" : "続けて問題を解きます。"),
        createButton("次へ", "button is-primary", goNext)
    );
}

function getTask(kind)
{
    return kind === "topic"
        ? `「見本」の文書と同じ話題の文書を、検索結果から${pickCount}件選んでください。`
        : "検索結果の文書が、入力した文章と似ている理由として、最も多い単語はどれですか。";
}

function showReady(step)
{
    showCard(
        createTextElement("h3", "", getTask(step.kind)),
        createTextElement("p", "", step.isPractice
            ? "練習です。操作を試してください。時間の制限はありません。"
            : `できるだけ正確に、早く答えてください。「始める」を押すと時間を測ります。制限時間は${limitSeconds / 60}分です。`),
        createButton("始める", "button is-primary", () => runQuestion(step))
    );
}

function runQuestion(step)
{
    const question = current.questions[step.kind][step.number];
    const view = createQuestionView(step, question, (state, chosen) => finish(state, chosen));
    setBody(view.element);
    view.element.querySelector("button")?.focus({ preventScroll: true });
    const startedAt = performance.now();
    const timer = step.isPractice ? undefined : setTimeout(() => finish("timeout", view.getChosen()), limitSeconds * 1000);
    let isDone = false;
    const finish = (state, chosen) => {
        if (isDone) return;
        isDone = true;
        clearTimeout(timer);
        current.finishQuestion = null;
        if (state === "quit") return;
        const seconds = Math.min((performance.now() - startedAt) / 1000, step.isPractice ? Infinity : limitSeconds);
        // 途中まで選んだ文書は、時間切れでも採点に使う
        const { score, chance } = grade(step.kind, question, state === "skipped" ? [] : chosen);
        if (!step.isPractice) {
            current.session.answers.push({
                condition: step.condition, position: step.block + 1, kind: step.kind, number: step.number + 1,
                query: question.nodes[0].document,
                chosen: chosen.map((value) => step.kind === "topic" ? String(question.nodes[value].document) : question.choices[value]),
                score, chance, seconds: Number(seconds.toFixed(2)), state,
                opened: view.usage.opened.size, similarUsed: view.usage.similar
            });
            saveCurrent();
        }
        if (step.isPractice) showFeedback(step, question, score);
        else if (state === "timeout") showTimeout();
        else goNext();
    };
    current.finishQuestion = (state) => finish(state, []);
}

function showFeedback({ kind }, question, score)
{
    showCard(
        createTextElement("h3", "", "練習の結果"),
        createTextElement("p", "", kind === "topic"
            ? `${pickCount}件のうち${Math.round(score * pickCount)}件が、見本と同じ分類でした。`
            : `正解は「${question.choices[question.answers[0]]}」です。${score === 1 ? "正解しました。" : ""}`),
        createButton("次へ", "button is-primary", goNext)
    );
}

function showTimeout()
{
    showCard(
        createTextElement("h3", "", "制限時間になりました"),
        createTextElement("p", "", "次へ進んでください。"),
        createButton("次へ", "button is-primary", goNext)
    );
}

// ---- 問題の画面 ----

/* 課題の説明、一覧か図、本文、回答欄を作る関数 */
function createQuestionView({ condition, kind }, /** @type {Question} */ question, onFinish)
{
    const { nodes, legend, sample, choices } = question;
    const isColored = condition !== "list";
    const colors = new Map(legend.map((word, i) => [word, categoryPalette[i]]));
    const getColor = (word) => colors.get(word) ?? otherCategoryColor;
    const targets = legend.map((keyword) => ({ keyword, color: getColor(keyword) }));
    const usage = { opened: new Set(), similar: 0 };
    /** @type {Set<number>} */
    const picked = new Set();
    let opened = null;
    const isTopic = kind === "topic";
    const getLabel = (i) => i === 0 ? "入力した文章" : i === sample ? `見本（文書${i}）` : `文書${i}`;

    const element = createTextElement("div", "usability-question", "");
    const tool = createTextElement("div", "usability-tool", "");
    const text = createTextElement("section", "usability-text", "");
    text.setAttribute("aria-label", "本文");
    text.tabIndex = 0;
    const answer = createTextElement("div", "usability-answer", "");

    const createText = (i) => {
        const body = createTextElement("p", "doc-text", nodes[i].text);
        // highlightWordは、本文をエスケープしたHTMLを返す
        if (isColored) body.innerHTML = highlightWord(nodes[i].text, targets);
        return body;
    };
    const createReason = (i) => createTextElement("p", "usability-reason",
        `似ている理由：${nodes[i].contributions.slice(0, 3).map(({ word, share }) => `${word} ${Math.round(share * 100)}%`).join("、")}`);

    const update = () => {
        element.querySelectorAll("[data-document]").forEach((item) => {
            const i = Number(item.dataset.document);
            item.classList.toggle("is-open", i === opened);
            item.classList.toggle("is-picked", picked.has(i));
            if (item instanceof SVGElement) item.setAttribute("aria-label", describe(i));
            else item.setAttribute("aria-pressed", String(i === opened));
        });
        const near = new Set(question.edges.flatMap(([a, b]) => a === opened ? [b] : b === opened ? [a] : []));
        element.querySelectorAll("circle[data-document]").forEach((circle) => {
            circle.classList.toggle("is-near", near.has(Number(circle.dataset.document)));
        });
        element.querySelectorAll("line[data-pair]").forEach((line) => {
            line.classList.toggle("is-near", opened !== null && line.dataset.pair.split(" ").includes(String(opened)));
        });
    };
    const describe = (i) => `${getLabel(i)}、理由は${nodes[i].keyword}${picked.has(i) ? "、選択済み" : ""}`;

    const open = (i) => {
        opened = i;
        if (i !== 0 && i !== sample) usage.opened.add(i);
        const header = createTextElement("div", "usability-text-header", "");
        header.append(createTextElement("h3", "", getLabel(i)));
        if (isTopic && i !== 0 && i !== sample) {
            const button = createButton("", "button is-small", () => {
                if (picked.has(i)) picked.delete(i);
                else if (picked.size < pickCount) picked.add(i);
                showPick();
            });
            const showPick = () => {
                button.textContent = picked.has(i) ? "選ぶのをやめる" : "この文書を選ぶ";
                button.disabled = !picked.has(i) && picked.size >= pickCount;
                button.classList.toggle("is-primary", !picked.has(i));
                update();
                showAnswer();
            };
            header.append(button);
            showPick();
        }
        text.replaceChildren(header, ...(isColored && i !== 0 ? [createReason(i)] : []), createText(i));
        text.scrollTop = 0;
        update();
    };

    // 回答欄
    const skip = createButton("わからない", "sub-button", () => onFinish("skipped", []));
    let chosenChoice = null;
    const showAnswer = () => {
        if (!isTopic) return;
        const list = createTextElement("div", "usability-picked", "");
        list.append(createTextElement("span", "", `選んだ文書 ${picked.size}/${pickCount}件`),
            ...[...picked].map((i) => createButton(getLabel(i), "sub-button", () => open(i))));
        const submit = createButton("回答する", "button is-primary", () => onFinish("answered", [...picked]));
        submit.disabled = picked.size < pickCount;
        answer.replaceChildren(list, submit, skip);
    };
    if (isTopic) {
        showAnswer();
    } else {
        const submit = createButton("回答する", "button is-primary", () => onFinish("answered", [chosenChoice]));
        submit.disabled = true;
        const group = createTextElement("div", "usability-choices", "");
        group.setAttribute("role", "radiogroup");
        group.setAttribute("aria-label", "選択肢");
        group.append(...choices.map((word, i) => createRadio("usability-choice", word, i, (value) => {
            chosenChoice = value;
            submit.disabled = false;
        })));
        answer.append(group, submit, skip);
    }

    // 一覧か図
    const shown = nodes.map((_, i) => i).slice(1);
    const createMark = (i) => {
        const dot = createTextElement("span", "legend-dot", "");
        dot.style.setProperty("--category-color", getColor(nodes[i].keyword));
        return dot;
    };
    const showList = (documents, note = null) => {
        const list = createTextElement("ul", "usability-items", "");
        list.append(...documents.map((i) => {
            const item = createTextElement("li", "", "");
            const button = createButton("", "usability-item", () => open(i));
            button.dataset.document = String(i);
            button.append(createTextElement("span", "usability-rank", i === sample ? "見本" : String(i)));
            button.classList.toggle("is-sample", i === sample);
            if (isColored) button.append(createMark(i), createTextElement("span", "usability-keyword", nodes[i].keyword));
            button.append(createTextElement("span", "usability-snippet", nodes[i].text.trim().slice(0, 90)));
            item.append(button);
            if (isColored) {
                const similar = createButton("似た文書", "sub-button", () => {
                    usage.similar += 1;
                    showList(nodes[i].similar, `${getLabel(i)}に似た文書 ${nodes[i].similar.length}件`);
                });
                similar.setAttribute("aria-label", `${getLabel(i)}に似た文書`);
                item.append(similar);
            }
            return item;
        }));
        const head = note === null ? [] : [createTextElement("div", "usability-filter", "")];
        head[0]?.append(createTextElement("strong", "", note), createButton("すべての検索結果に戻る", "sub-button", () => showList(shown)));
        tool.replaceChildren(...(isColored ? [createLegend()] : []), ...head, list);
        tool.scrollTop = 0;
        update();
    };
    // 件数は表示しない。凡例の順番は文字の順で、件数とは関係がない
    const createLegend = () => {
        const box = createTextElement("div", "usability-legend", "");
        const add = (color, word) => {
            const item = createTextElement("span", "", "");
            const dot = createTextElement("span", "legend-dot", "");
            dot.style.setProperty("--category-color", color);
            item.append(dot, word);
            box.append(item);
        };
        legend.forEach((word) => add(getColor(word), word));
        if (nodes.slice(1).some(({ keyword }) => !colors.has(keyword))) add(otherCategoryColor, "そのほか");
        return box;
    };
    if (condition === "figure") tool.append(createLegend(), createFigure(question, { getColor, getLabel, describe, open }));
    else showList(shown);

    const task = createTextElement("div", "usability-task", "");
    task.append(createTextElement("p", "", getTask(kind)),
        ...(isTopic ? [createButton("見本を読む", "sub-button", () => open(sample))] : []),
        createButton("入力した文章を読む", "sub-button", () => open(0)));
    const main = createTextElement("div", "usability-main", "");
    main.append(tool, text);
    element.append(task, main, answer);
    open(isTopic ? sample : 0);
    return { element, usage, getChosen: () => isTopic ? [...picked] : chosenChoice === null ? [] : [chosenChoice] };
}

/* 図を作る関数。丸は、クリックかEnterキーで選べる */
function createFigure(/** @type {Question} */ { nodes, edges, sample }, { getColor, getLabel, describe, open })
{
    const create = (name, attributes) => {
        const element = document.createElementNS("http://www.w3.org/2000/svg", name);
        Object.entries(attributes).forEach(([key, value]) => element.setAttribute(key, String(value)));
        return element;
    };
    const pad = 24;
    const [left, top] = [Math.min(...nodes.map(({ x }) => x)) - pad, Math.min(...nodes.map(({ y }) => y)) - pad];
    const width = Math.max(...nodes.map(({ x }) => x)) + pad - left;
    const height = Math.max(...nodes.map(({ y }) => y)) + pad - top;
    const figure = createTextElement("div", "usability-figure", "");
    const svg = create("svg", { viewBox: `${left} ${top} ${width} ${height}`, role: "group", "aria-label": "検索結果の図" });
    const tooltip = createTextElement("div", "usability-tooltip", "");
    tooltip.hidden = true;
    svg.append(...edges.map(([a, b]) => create("line", { x1: nodes[a].x, y1: nodes[a].y, x2: nodes[b].x, y2: nodes[b].y, "data-pair": `${a} ${b}` })));
    // 入力した文章と見本は、ほかの文書に隠れないように最後に描く
    const order = nodes.map((_, i) => i).filter((i) => i !== 0 && i !== sample).concat(sample === null ? [0] : [0, sample]);
    order.forEach((i) => {
        const { x, y, r, keyword, text } = nodes[i];
        const circle = create("circle", { cx: x, cy: y, r, fill: getColor(keyword), "data-document": i, tabindex: 0, role: "button" });
        circle.classList.toggle("is-query", i === 0);
        circle.classList.toggle("is-sample", i === sample);
        const show = () => {
            tooltip.textContent = `${describe(i)}\n${text.trim().slice(0, 80)}`;
            tooltip.hidden = false;
            const [box, own] = [figure.getBoundingClientRect(), circle.getBoundingClientRect()];
            const isRight = own.left - box.left > box.width / 2;
            tooltip.style.left = isRight ? "auto" : `${own.right - box.left + 8}px`;
            tooltip.style.right = isRight ? `${box.right - own.left + 8}px` : "auto";
            tooltip.style.top = `${Math.max(0, Math.min(own.top - box.top, box.height - tooltip.offsetHeight))}px`;
        };
        circle.addEventListener("pointerenter", show);
        circle.addEventListener("focus", show);
        for (const name of ["pointerleave", "blur"]) circle.addEventListener(name, () => { tooltip.hidden = true; });
        circle.addEventListener("click", () => open(i));
        circle.addEventListener("keydown", (/** @type {KeyboardEvent} */ event) => {
            if (event.key !== "Enter" && event.key !== " ") return;
            event.preventDefault();
            open(i);
        });
        svg.append(circle);
        if (i === 0 || i === sample) {
            const label = create("text", { x, y: y - r - 8, "text-anchor": "middle" });
            label.textContent = i === 0 ? getLabel(0) : "見本";
            svg.append(label);
        }
    });
    figure.append(svg, tooltip);
    return figure;
}

// ---- 評価と結果 ----

function createRadio(name, text, value, onChange)
{
    const label = createTextElement("label", "usability-radio", "");
    const input = document.createElement("input");
    input.type = "radio";
    input.name = name;
    input.value = String(value);
    input.addEventListener("change", () => onChange(value));
    label.append(input, text);
    return label;
}

function createChoices(title, name, options, onChange)
{
    const field = createTextElement("fieldset", "usability-scale", "");
    field.append(createTextElement("legend", "", title), ...options.map(({ text, value }) => createRadio(name, text, value, onChange)));
    return field;
}

function showRating({ condition })
{
    const values = { ease: null, confidence: null };
    const next = createButton("次へ", "button is-primary", () => {
        current.session.ratings.push({ condition, ...values });
        saveCurrent();
        goNext();
    });
    next.disabled = true;
    const createScale = (key, title, low, high) => createChoices(title, `usability-${key}`,
        Array.from({ length: 7 }, (_, i) => ({ value: i + 1, text: `${i + 1}${i === 0 ? `（${low}）` : i === 6 ? `（${high}）` : ""}` })),
        (value) => {
            values[key] = value;
            next.disabled = values.ease === null || values.confidence === null;
        });
    showCard(
        createTextElement("h3", "", `「${getName(conditions, condition)}」の画面について答えてください`),
        createScale("ease", "使いやすかったですか", "使いにくい", "使いやすい"),
        createScale("confidence", "答えに自信がありますか", "ない", "ある"),
        next
    );
}

function showFinal()
{
    const { session } = current;
    const comment = document.createElement("textarea");
    comment.id = "usability-comment";
    comment.rows = 4;
    comment.maxLength = 1000;
    const label = createTextElement("label", "", "気づいたことがあれば書いてください（名前など、個人が分かることは書かないでください）");
    label.htmlFor = comment.id;
    const done = createButton("終了する", "button is-primary", () => {
        session.comment = comment.value.trim();
        session.isFinished = true;
        saveCurrent();
        close(session.isTrial ? "お試しが終わりました。" : `参加者番号${session.participant}の記録を保存しました。`);
        if (!session.isTrial) find("#usability-participant", HTMLInputElement).value = String(getNextParticipant());
    });
    done.disabled = true;
    showCard(
        createChoices("また使うなら、どの画面がよいですか", "usability-preference",
            conditions.map(({ code, name }) => ({ text: name, value: code })), (value) => {
                session.preference = value;
                done.disabled = false;
            }),
        label, comment, done
    );
}

function close(message)
{
    const own = current.session;
    current = null;
    setBody();
    find("#usability-dialog", HTMLDialogElement).close();
    setStatus(message);
    showResult(own.isTrial && own.isFinished ? own : null);
    document.querySelector("#usability-result").scrollIntoView({ block: "nearest" });
}

function quit()
{
    if (!current || !confirm("中断しますか。ここまでの回答は「途中」として残り、集計には使いません。")) return;
    current.finishQuestion?.("quit");
    close("中断しました。");
}

function getNextParticipant()
{
    const numbers = loadSessions().filter((session) => !session.isTrial && session.collection === collectionName)
        .map(({ participant }) => participant);
    return Math.min(999, Math.max(0, ...numbers) + 1);
}

const formatPercent = (value) => `${(value * 100).toFixed(0)}%`;
const formatSeconds = (value) => `${value.toFixed(1)}秒`;

/* 記録の集計を表示する関数。ownは、直前に終えたお試しの記録 */
function showResult(own = null)
{
    const section = document.querySelector("#usability-result");
    const all = loadSessions();
    section.hidden = all.length === 0;
    if (all.length === 0) return section.replaceChildren();

    const finished = all.filter((session) => session.isFinished && !session.isTrial && session.collection === collectionName);
    const unfinished = all.filter((session) => !session.isFinished).length;
    const trials = all.filter(({ isTrial }) => isTrial).length;
    const remove = createButton("記録をすべて消す", "sub-button", () => {
        if (!confirm(`${all.length}件の記録を、ブラウザから消します。元に戻せません。先にCSVで保存しましたか。`)) return;
        saveSessions([]);
        find("#usability-participant", HTMLInputElement).value = "1";
        showResult();
        setStatus("記録を消しました。");
    });
    const createSave = (name, getRows) => {
        const button = createCsvButton(`人による比較_${name}`, () => getRows(all));
        button.textContent = `${name}をCSVで保存`;
        return button;
    };
    const actions = createTextElement("div", "usability-actions", "");
    actions.append(createSave("回答", getAnswerRows), createSave("評価", getRatingRows), remove);
    const children = [
        createHeader("usability-result-title", "記録と集計", actions),
        createTextElement("p", "compare-note",
            `このブラウザにある記録は${all.length}件です（お試し${trials}件、途中で終わったもの${unfinished}件を含む）。記録はサーバーに送らず、このブラウザだけに保存しています。「回答」は1問ごとの正答率と時間、「評価」は画面ごとの使いやすさと感想です。`)
    ];
    if (own) children.push(createTable("今回のお試しの結果", ["問題", "画面", "課題", "正答率", "時間", "回答"],
        own.answers.map((answer, i) => [`${i + 1}問目`, getName(conditions, answer.condition), getName(kinds, answer.kind),
            formatPercent(answer.score), formatSeconds(answer.seconds), stateLabels[answer.state]])));
    if (finished.length > 0) children.push(...createSummary(finished));
    else children.push(createTextElement("p", "compare-note", "本番の記録がたまると、画面ごとの平均と差をここに表示します。"));
    section.replaceChildren(...children);
}

/** @param {Session[]} sessions */
function createSummary(sessions)
{
    const settings = new Set(sessions.map(({ seed, count, documents }) => `${seed}/${count}/${documents}`));
    const rows = kinds.flatMap(({ code: kind, name }) => conditions.flatMap(({ code, name: condition }) => {
        const values = collect(sessions, kind, code).filter(Boolean);
        return values.length === 0 ? [] : [[`${name}：${condition}`, formatPercent(summarize(values.map(({ score }) => score)).mean),
            formatSeconds(summarize(values.map(({ seconds }) => seconds)).mean), values.length]];
    }));
    const pairs = [["figure", "colored"], ["colored", "list"], ["figure", "list"]];
    const formatDifference = (values, scale, unit, digits) => {
        const { mean, margin } = summarize(values);
        const sign = mean > 0 ? "+" : "";
        if (margin === null) return `${sign}${(mean * scale).toFixed(digits)}${unit}`;
        return `${sign}${(mean * scale).toFixed(digits)}${unit}（±${(margin * scale).toFixed(digits)}）${Math.abs(mean) > margin ? "*" : ""}`;
    };
    const differences = kinds.flatMap(({ code: kind, name }) => pairs.flatMap(([a, b]) => {
        const [first, second] = [collect(sessions, kind, a), collect(sessions, kind, b)];
        const both = first.flatMap((value, i) => value && second[i] ? [[value, second[i]]] : []);
        return both.length === 0 ? [] : [[`${name}：${getName(conditions, a)}−${getName(conditions, b)}`,
            formatDifference(both.map(([x, y]) => x.score - y.score), 100, "ポイント", 1),
            formatDifference(both.map(([x, y]) => x.seconds - y.seconds), 1, "秒", 1)]];
    }));
    const ratings = conditions.map(({ code, name }) => {
        const own = sessions.flatMap((session) => session.ratings.filter(({ condition }) => condition === code));
        const show = (key) => own.length === 0 ? "—" : summarize(own.map((rating) => rating[key])).mean.toFixed(1);
        return [name, show("ease"), show("confidence"), `${sessions.filter(({ preference }) => preference === code).length}人`];
    });
    return [
        createTextElement("p", "compare-summary", `「${collectionName}」の本番の記録：${sessions.length}人`),
        ...(settings.size > 1 ? [createTextElement("p", "compare-note", "注意：乱数の種、問題数、検索件数が違う記録が混ざっています。")] : []),
        createTable("画面ごとの平均", ["課題と画面", "正答率", "時間", "人数"], rows),
        createTable("画面の差（同じ参加者の中での差の平均）", ["比べる画面", "正答率の差", "時間の差"], differences),
        createTable("画面の評価（7段階の平均）", ["画面", "使いやすさ", "答えの自信", "また使いたい"], ratings),
        createTextElement("p", "compare-note", sessions.length < minParticipants
            ? `差の誤差は、${minParticipants}人以上になると表示します。人数が少ないうちは、差があるかどうかを判断できません。`
            : "±は95%信頼区間、*は誤差の範囲を超えた差です。値を見ながら人数を増やすと、偶然の差を拾いやすくなります。人数は、始める前に決めてください。"),
        createTextElement("p", "compare-note", "「最も多い理由を選ぶ」では、普通の一覧だけが理由の単語を表示しません。この課題で比べる意味があるのは、色分けした一覧と図です。")
    ];
}

/** @param {Session[]} sessions */
function getAnswerRows(sessions)
{
    return [
        ["記録ID", "開始日時", "種類", "状態", "参加者番号", "データ", "乱数の種", "検索件数", "画面", "画面の順番", "課題", "問題番号",
            "クエリの文書番号", "選んだもの", "正答率", "でたらめに選んだときの正答率", "時間(秒)", "回答", "開いた文書の数", "似た文書を使った回数"],
        ...sessions.flatMap((session) => session.answers.map((answer) => [
            session.id, session.startedAt, session.isTrial ? "お試し" : "本番", session.isFinished ? "完了" : "途中", session.participant ?? "",
            session.collection, session.seed, session.documents, getName(conditions, answer.condition), answer.position, getName(kinds, answer.kind),
            answer.number, answer.query, answer.chosen.join(" / "), Number(answer.score.toFixed(4)), Number(answer.chance.toFixed(4)),
            answer.seconds, stateLabels[answer.state], answer.opened, answer.similarUsed
        ]))
    ];
}

/** @param {Session[]} sessions */
function getRatingRows(sessions)
{
    return [
        ["記録ID", "開始日時", "種類", "状態", "参加者番号", "データ", "画面", "使いやすさ(1-7)", "答えの自信(1-7)", "また使いたい画面", "感想"],
        ...sessions.flatMap((session) => session.ratings.map(({ condition, ease, confidence }) => [
            session.id, session.startedAt, session.isTrial ? "お試し" : "本番", session.isFinished ? "完了" : "途中", session.participant ?? "",
            session.collection, getName(conditions, condition), ease, confidence,
            session.preference ? getName(conditions, session.preference) : "", session.comment
        ]))
    ];
}

export function setupUsability()
{
    find("#usability-participant", HTMLInputElement).value = String(getNextParticipant());
    document.querySelector("#usability-trial").addEventListener("click", () => start(true));
    document.querySelector("#usability-start").addEventListener("click", () => start(false));
    document.querySelector("#usability-quit").addEventListener("click", quit);
    document.querySelector("#usability-dialog").addEventListener("cancel", (event) => {
        // Escキーで、確認せずに閉じないようにする
        event.preventDefault();
        quit();
    });
    showResult();
}
