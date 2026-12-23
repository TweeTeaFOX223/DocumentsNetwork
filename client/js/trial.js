// 追加の検討。検索対象の文書から多数のクエリを自動で作り、方法を比べる
import { postJson } from "./api.js";
import { createCsvButton, createHeader, createTable } from "./compare.js";
import { createTextElement, find } from "./dom.js";
import { modeName } from "./mode.js";
import { currentCollection } from "./store.js";

/** @typedef {import("./types.js").TrialReply} Reply */
/** @typedef {import("./types.js").TrialMetric} Metric */
/**
 * freshは、新規モードでの表示。rowsは比べる方法（基準になる論文の方法を含む）で、省くとすべてを表示する。freshのない実験は、新規モードでは選べない
 * @typedef {{ code: string, name: string, about: string, reading: string[], batch?: number, fresh?: { about?: string, rows?: string[], hiddenMetrics?: string[], reading?: string[] } }} Kind
 */

const maxCount = 1000;
const defaultBatch = 10;
/** 1度にまとめて頼める数。サーバーのMAX_COUNTと同じ */
const maxBatch = 500;
const judgeNames = { auto: "自動の正解", category: "同じ分類" };

/** @type {Kind[]} */
const allKinds = [
    {
        code: "reading",
        fresh: {
            rows: ["普通の一覧", "論文の図の線をたどる", "半分ずつ混ぜた図の線をたどる", "一覧の「似た文書」ボタン", "話題ごとに検索", "話題ごとに検索＋「似た文書」ボタン", "参考：正しい区切りで検索＋ボタン"]
        },
        name: "読み方の比較（検索対象から作る自動評価、話題ごとの検索）",
        about: "無作為に選んだ文書をつないでクエリにし、20件読むまでに見つかる関連文書を、一覧、図、「似た文書」ボタン、話題ごとの検索で比べます。関連文書を見つけたら、似た文書へ移る読み方を再現します。",
        reading: [
            "正解のあるデータと方法の順位が合うことを確かめたのは、話題が2〜3個のときのα-nDCGと、話題が1個のときの関連文書の合計です。ほかの値は参考にしてください。",
            "「自動の正解」は、つないだ元の文書を1件ずつ検索した上位10件を関連文書とみなします。人が付けた正解がないデータでも使えますが、TF-IDFの検索を正解の代わりにするため、TF-IDFを使わない方法には不利です。",
            "「同じ分類」は、元の文書と同じ分類の文書を関連文書とみなします。分類は、データの分類か、ファイル名から推定したものです。分類が小さすぎるクエリと、つないだ文書の分類が同じクエリは数えません。",
            "話題が1個のときは、文を1つおきに分け、片方をクエリに、もう片方を自動の正解を決める検索に使います。長い文書は、先頭から60文だけを使います。"
        ]
    },
    {
        code: "split",
        fresh: {},
        name: "話題の分け方の正確さ",
        about: "1〜3件の文書の先頭をつなぎ、「話題ごとに分けて検索する」と同じ計算で、元の文書の境目を当てられるかを調べます。",
        reading: [
            "区切りの一致率は、2つの文が同じ話題かどうかの判定が、元の文書と一致した組の割合です。",
            "分けやすさも同じデータの文書をつないで決めているため、利用者が書いた文章では、これより正確さが下がる可能性があります。"
        ]
    },
    {
        code: "methods",
        name: "話題の分け方の比較（先行研究の方法）",
        about: "1〜3件の文書の先頭をつなぎ、元の文書の境目を当てる正確さを、「話題ごとに分けて検索する」の分け方と、先行研究の考え方で作った分け方で比べます。",
        reading: [
            "「3文まで」「60文まで」は、1つの文書から使う文の数の上限です。",
            "「同じ式」は、文のまとまりごとのベクトルの長さの合計から、まとまりの数に比例する値を引く式です。検索結果の代わりに単語を使うと、公開されているtextsplitなどの既存の方法に近くなります。",
            "阿部ほかの方法は、文ごとの検索結果によく出る単語を文に加え、隣の文と共通する単語が少ない所で区切ります。元の論文と違い、Webではなく検索対象を検索し、不要語の辞書の代わりに、1割より多い文書に出る単語を除きます。",
            "「論文の設定」は、共通する単語が1つもない所で区切ります。ほかの方法の分けやすさや基準は、どれも同じ手順で、検索対象から自動で決めます。"
        ]
    },
    {
        code: "layout",
        fresh: {
            about: "文書をクエリにして検索した100件（クエリ文書を含む）の図を、論文が勧めるばねモデル法と、追加した方法で描き、評価指標を比べます。",
            rows: ["ばねモデル法（KK、論文の推奨）", "KKCE＋縦横比を保つ", "t-FDP＋縦横比を保つ＋重なりの除去"],
            hiddenMetrics: ["on", "cv", "似ているほど線が短い（順位相関）", "近い順に20件読んで見つかる件数"],
            reading: ["KKCEは、離れた文書同士の距離（ストレス）を保つことに向きます。t-FDPは、つながった文書を近くに集めること（近傍の保存率）に向きます。"]
        },
        name: "配置方法の比較",
        about: "文書をクエリにして検索した100件（クエリ文書を含む）の図を、論文の4つの方法と、追加した方法で描き、評価指標を比べます。",
        reading: [
            "「似ているほど線が短い」は、線で結ばれた文書の「1−類似度」と、描かれた線の長さの順位相関です。",
            "「近い順に20件読んで見つかる件数」は、検索結果の上位10件を正解とみなし、見つけた正解に画面で近い文書から読んだときの件数です。"
        ]
    },
    {
        code: "damage",
        fresh: {},
        name: "図を壊したときの、指標の変化",
        about: "ばねモデル法の図で、文書の位置を無作為に入れ替えます。図が壊れるほど値が悪くなる指標なら、壊れた図を見分けられます。",
        reading: [
            "cvは、入れ替える割合を10%からさらに増やすと小さくなり、良くなったように見えます。onは、丸の置かれる場所が変わらないため、値も変わりません。",
            "紛らわしい文書の数と近傍の保存率は、入れ替えるほど悪くなります。"
        ]
    },
    {
        code: "stability",
        fresh: {
            rows: ["ばねモデル法（KK、論文の推奨）", "KKCE＋縦横比を保つ", "KKCE＋縦横比を保つ＋始める位置と向きを決める", "上に加え、前の図から計算する"]
        },
        name: "図の安定性",
        about: "同じ検索結果を別の乱数で描き直したときと、検索件数を変えたときに、図がどれだけ変わるかを調べます。",
        batch: 5,
        reading: [
            "移動は、両方の図にある文書が動いた距離の平均です。図の大きさは1600×700ピクセルです。",
            "形のずれは、2つの図を回転、反転、拡大縮小して最もよく重ねたときに残る差で、0なら同じ形です。",
            "「始める位置と向きを決める」は、設定の「図の形を安定させる」に当たります。アプリでは乱数の種も決めるため、同じ条件なら同じ図になります。ここでは、種を変えた場合を測っています。"
        ]
    },
    {
        code: "links",
        fresh: { rows: ["類似貢献度（論文）", "類似貢献度と通常の類似度を半分ずつ", "参考：無作為に結んだ場合"] },
        name: "線の結び方",
        about: "どの類似度で線を結ぶかによって、結ばれる文書がどう変わるかを調べます。",
        reading: [
            "類似貢献度（論文）は「どの単語で似ているか」が同じ文書を、通常の類似度は文書全体が似た文書を結びやすい方法です。",
            "半分ずつは、設定の「通常の類似度も使って線を結ぶ」に当たります。クエリ文書の線は数えません。"
        ]
    },
    {
        code: "keywords",
        fresh: {},
        name: "説明語の偏りと、説明語を消したときの変化",
        about: "説明語が1つの単語に偏る図の割合と、説明語をクエリから除いたときに、その文書が検索結果から外れる割合を調べます。",
        batch: 5,
        reading: [
            "除いたときに外れるほど、その単語が似ている理由になっています。調べる文書は、2位から70位までの6件です。",
            "消す実験では、クエリの先頭60語だけを使います。"
        ]
    },
    {
        code: "search",
        fresh: {},
        name: "検索方法の比較",
        about: "文書の一部をクエリにし、残りの部分を見つけられるかを調べます。すべての文書から同じ部分を取り除いた、実験用の索引を作ります。",
        batch: maxBatch,
        reading: ["80文字より短い文書は、クエリに使いません。"]
    },
    {
        code: "concentration",
        name: "類似貢献度の集中",
        about: "類似度の半分や8割を占めるまでに、いくつの単語が必要かを、論文の方法と比較法で比べます。",
        reading: ["語数が少ないほど、似ている理由が少数の単語に集まっています。検索件数は、クエリ文書を含む100件です。"]
    }
];
const isNew = modeName === "new";
const kinds = allKinds.filter(({ fresh }) => !isNew || fresh)
    .map((kind) => isNew ? { ...kind, about: kind.fresh.about ?? kind.about, reading: kind.fresh.reading ?? kind.reading } : kind);

/* 新規モードで、有望な方法と指標だけを残す関数。最も良い方法の割合は、論文の4つの方法を比べるものなので省く */
function narrow(/** @type {Reply} */ reply, /** @type {Kind} */ { fresh })
{
    const rows = reply.rows.map((_, index) => index).filter((index) => !fresh.rows || fresh.rows.includes(reply.rows[index]));
    const metrics = reply.metrics.map((_, index) => index).filter((index) => !fresh.hiddenMetrics?.includes(reply.metrics[index].name));
    return {
        ...reply,
        rows: rows.map((index) => reply.rows[index]),
        metrics: metrics.map((index) => reply.metrics[index]),
        base: reply.base === null ? null : rows.indexOf(reply.base),
        contest: null,
        values: reply.values.map((query) => rows.map((row) => metrics.map((metric) => query[row][metric])))
    };
}

/** @type {AbortController | null} */
let running = null;

const getKind = () => kinds.find(({ code }) => code === find("#trial-kind", HTMLSelectElement).value);
const average = (values) => values.reduce((sum, value) => sum + value, 0) / values.length;

function setStatus(text, isError = false)
{
    const status = document.querySelector("#trial-status");
    status.textContent = text;
    status.classList.toggle("is-error", isError);
}

function showOptions()
{
    const kind = getKind();
    document.querySelector("#trial-about").textContent = kind.about;
    document.querySelectorAll(".trial-option").forEach((/** @type {HTMLElement} */ option) => {
        option.hidden = option.dataset.kind !== kind.code;
    });
}

/* 実験の条件。サーバーに送る内容と、結果に表示する説明を返す関数 */
function getOptions(kind)
{
    const select = (selector) => find(selector, HTMLSelectElement);
    if (kind.code === "reading") {
        const topics = Number(select("#trial-topics").value);
        return { payload: { topics }, label: `話題${topics}個` };
    }
    if (kind.code === "keywords") {
        const input = select("#trial-ranking");
        return { payload: { ranking: input.value }, label: input.selectedOptions[0].text };
    }
    if (kind.code === "search") {
        const input = select("#trial-half");
        return { payload: { half: input.value === "half" }, label: `クエリは${input.selectedOptions[0].text}` };
    }
    return { payload: {}, label: "" };
}

async function runTrial()
{
    if (running) return;
    const kind = getKind();
    const count = Number(find("#trial-count", HTMLInputElement).value);
    const seed = Number(find("#trial-seed", HTMLInputElement).value);
    if (!Number.isInteger(count) || count < 1 || count > maxCount) return setStatus(`クエリの数は、1から${maxCount}までの整数にしてください。`, true);
    if (!Number.isInteger(seed) || seed < 0 || seed > 4294967295) return setStatus("乱数の種は、0から4294967295までの整数にしてください。", true);

    const { payload, label } = getOptions(kind);
    const controller = new AbortController();
    running = controller;
    setRunning(true);
    /** @type {Reply | null} */
    let result = null;
    let offset = 0;
    try {
        while (offset < count) {
            setStatus(`${offset}/${count}件のクエリを計算しました…`);
            const size = Math.min(kind.batch ?? defaultBatch, count - offset);
            /** @type {Reply} */
            const reply = await postJson("./api/trial",
                { ...payload, collection: currentCollection, kind: kind.code, seed, offset, count: size }, controller.signal);
            if (result) {
                result.values.push(...reply.values);
                result.skipped += reply.skipped;
            } else {
                result = reply;
            }
            offset += size;
            if (!reply.hasMore) break;
        }
        setStatus(result.values.length > 0
            ? `${result.values.length}件のクエリで測りました。`
            : "条件に合うクエリがありませんでした。データの文書が短すぎるか、少なすぎる可能性があります。", result.values.length === 0);
    } catch (error) {
        if (controller.signal.aborted) setStatus(`中止しました（${result?.values.length ?? 0}件のクエリを計算済み）。`, true);
        else setStatus(error.message, true);
    } finally {
        running = null;
        setRunning(false);
    }
    if (result && result.values.length > 0) showResult(kind, label, seed, isNew ? narrow(result, kind) : result);
}

function setRunning(isRunning)
{
    find("#run-trial", HTMLButtonElement).disabled = isRunning;
    document.querySelector("#cancel-trial").hidden = !isRunning;
}

/* 方法と指標ごとの、クエリの数、平均、基準の行との差と、その95%信頼区間を求める関数 */
export function summarize(/** @type {Reply} */ { rows, metrics, base, values })
{
    return rows.map((_, row) => metrics.map((_, metric) => {
        const own = values.map((query) => query[row][metric]).filter((value) => value !== null);
        const pairs = base === null || base === row ? [] : values
            .filter((query) => query[row][metric] !== null && query[base][metric] !== null)
            .map((query) => query[row][metric] - query[base][metric]);
        const difference = pairs.length > 0 ? average(pairs) : null;
        // クエリごとの差の平均の、正規近似による95%信頼区間
        const margin = pairs.length > 1
            ? 1.96 * Math.sqrt(average(pairs.map((pair) => (pair - difference) ** 2)) / (pairs.length - 1))
            : null;
        return {
            count: own.length,
            mean: own.length > 0 ? average(own) : null,
            difference,
            margin,
            isDifferent: margin !== null && Math.abs(difference) > margin
        };
    }));
}

/* 順位相関(スピアマン)。同じ値には、順位の平均を付ける */
export function rankCorrelation(a, b)
{
    const rank = (values) => values.map((value) =>
        values.filter((other) => other < value).length + (values.filter((other) => other === value).length - 1) / 2);
    const [x, y] = [rank(a), rank(b)];
    const mean = (a.length - 1) / 2;
    const product = (p, q) => p.reduce((sum, value, index) => sum + (value - mean) * (q[index] - mean), 0);
    const scale = Math.sqrt(product(x, x) * product(y, y));
    return scale > 0 ? product(x, y) / scale : null;
}

/** @param {Metric} metric */
function formatValue({ digits, isPercent }, value)
{
    if (value === null || !Number.isFinite(value)) return "—";
    return isPercent ? `${(value * 100).toFixed(digits)}%` : value.toFixed(digits);
}

/** @param {Metric} metric */
const getMetricName = ({ name, judge }) => judge ? `${name}（${judgeNames[judge]}）` : name;

/** @param {Metric} metric */
const getArrow = ({ isHigh }) => isHigh === null ? "" : isHigh ? "↑" : "↓";

/** 参考の行は、最も良い方法に数えない */
const isReference = (name) => name.startsWith("参考");

/* 自動の正解と、分類による正解で、方法の順位がどれだけ合うかを説明する関数 */
function describeAgreement(/** @type {Reply} */ { rows, metrics }, summary)
{
    return metrics.flatMap((metric, index) => {
        const other = metrics.findIndex(({ name, judge }) => judge === "category" && name === metric.name);
        if (metric.judge !== "auto" || other < 0) return [];
        const pairs = rows
            .map((name, row) => ({ name, auto: summary[row][index].mean, category: summary[row][other].mean }))
            .filter(({ name, auto, category }) => !isReference(name) && auto !== null && category !== null);
        const value = pairs.length > 2 ? rankCorrelation(pairs.map(({ auto }) => auto), pairs.map(({ category }) => category)) : null;
        return value === null ? [] : [`${metric.name} ${value.toFixed(2)}`];
    });
}

/* 論文の4つの方法の中で、最も良かったクエリの割合の表を作る関数 */
function createContest(/** @type {Reply} */ { rows, metrics, contest, values })
{
    const judged = metrics.map((metric, index) => ({ metric, index })).filter(({ metric }) => metric.isHigh !== null);
    const names = rows.slice(0, contest);
    const cells = names.map((name, row) => [name, ...judged.map(({ metric, index }) => {
        const known = values.filter((query) => query.slice(0, contest).every((line) => line[index] !== null));
        const wins = known.filter((query) => {
            const all = query.slice(0, contest).map((line) => line[index]);
            // 計算の誤差だけの違いは、同点とみなす
            return Math.abs(all[row] - (metric.isHigh ? Math.max(...all) : Math.min(...all))) < 1e-9;
        });
        return known.length > 0 ? `${(100 * wins.length / known.length).toFixed(1)}%` : "—";
    })]);
    return createTable("論文の4つの方法の中で、最も良かったクエリの割合（同点を含む）", ["配置方法", ...judged.map(({ metric }) => metric.name)], cells);
}

/** @param {Kind} kind */
function showResult(kind, label, seed, /** @type {Reply} */ result)
{
    const { rows, metrics, base, values, skipped, contest } = result;
    const summary = summarize(result);
    const isKnown = metrics.map((_, index) => summary.some((row) => row[index].mean !== null));
    const shown = metrics.map((metric, index) => ({ metric, index })).filter(({ index }) => isKnown[index]);
    const lines = rows.map((name, row) => ({ name, row })).filter(({ row }) => summary[row].some(({ mean }) => mean !== null));

    const table = createTable(`${kind.name}${label ? `（${label}）` : ""}`,
        ["方法", ...shown.map(({ metric }) => `${getMetricName(metric)}${getArrow(metric)}`)],
        lines.map(({ name, row }) => [name, ...shown.map(({ metric, index }) => {
            const { mean, isDifferent } = summary[row][index];
            return `${formatValue(metric, mean)}${isDifferent ? "*" : ""}`;
        })]));
    // 列ごとに、最も良い値を太字にする。表示が同じ値は、すべて太字にする
    shown.forEach(({ metric, index }, column) => {
        const candidates = lines.filter(({ name, row }) => !isReference(name) && summary[row][index].mean !== null);
        if (metric.isHigh === null || base === null || candidates.length < 2) return;
        const means = candidates.map(({ row }) => summary[row][index].mean);
        const best = formatValue(metric, metric.isHigh ? Math.max(...means) : Math.min(...means));
        lines.forEach(({ name, row }, position) => {
            if (isReference(name) || formatValue(metric, summary[row][index].mean) !== best) return;
            table.querySelectorAll("tbody tr")[position].children[column + 1].classList.add("is-best");
        });
    });

    const agreement = describeAgreement(result, summary);
    const notes = [
        `${values.length}件のクエリの平均です（乱数の種${seed}）。${skipped > 0 ? `条件に合わない${skipped}件は除きました。` : ""}↑は大きいほど、↓は小さいほど良い値です。`
            + (base === null ? "" : `太字は、列の中で最も良い値です。*は、「${rows[base]}」との差が誤差の範囲を超えた値です（95%信頼区間）。`),
        ...(agreement.length > 0 ? [`自動の正解で付けた方法の順位と、同じ分類を正解にして付けた順位の相関（1が完全な一致）：${agreement.join("、")}。`] : []),
        ...(metrics.some(({ judge }, index) => judge === "category" && !isKnown[index]) ? ["このデータには使える分類がないため、「同じ分類」の値は計算していません。"] : []),
        ...kind.reading
    ];
    const csv = createCsvButton(`検証_${kind.code}`, () => [
        ["実験", "条件", "乱数の種", "方法", "指標", "クエリの数", "平均", "基準の方法", "基準との差", "差の95%信頼区間の幅（±）"],
        ...lines.flatMap(({ name, row }) => shown.map(({ metric, index }) => {
            const { count, mean, difference, margin } = summary[row][index];
            const scale = metric.isPercent ? 100 : 1;
            const cell = (value) => value === null ? "" : Number((value * scale).toFixed(5));
            return [kind.name, label, seed, name, `${getMetricName(metric)}${metric.isPercent ? "(%)" : ""}`, count, cell(mean),
                difference === null ? "" : rows[base], cell(difference), cell(margin)];
        }))
    ]);
    const section = document.querySelector("#trial-result");
    section.replaceChildren(
        createHeader("trial-result-title", "多数のクエリでの比較", csv), table,
        ...(contest === null ? [] : [createContest(result)]),
        ...notes.map((note) => createTextElement("p", "compare-note", note)));
    section.hidden = false;
    section.scrollIntoView({ block: "nearest" });
}

export function setupTrial()
{
    const select = find("#trial-kind", HTMLSelectElement);
    select.replaceChildren(...kinds.map(({ code, name }) => new Option(name, code)));
    select.addEventListener("change", showOptions);
    document.querySelector("#run-trial").addEventListener("click", runTrial);
    document.querySelector("#cancel-trial").addEventListener("click", () => running?.abort());
    showOptions();
}
