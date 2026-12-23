// 「人による比較」の、画面の順番、採点、集計。画面には触れない

/** @typedef {"list" | "colored" | "figure"} Condition */
/** @typedef {"topic" | "reason"} Kind */

/** @type {{ code: Condition, name: string }[]} */
export const conditions = [
    { code: "list", name: "一覧" },
    { code: "colored", name: "色分けした一覧" },
    { code: "figure", name: "図" }
];
/** @type {{ code: Kind, name: string }[]} */
export const kinds = [
    { code: "topic", name: "同じ話題を選ぶ" },
    { code: "reason", name: "最も多い理由を選ぶ" }
];
/** 「同じ話題を選ぶ」で選ぶ文書の数 */
export const pickCount = 3;

// 6人で、どの画面も、1番目から3番目に2回ずつ、ほかの画面の直後に2回ずつ出る
/** @type {Condition[][]} */
const orders = [
    ["list", "colored", "figure"],
    ["colored", "figure", "list"],
    ["figure", "list", "colored"],
    ["figure", "colored", "list"],
    ["list", "figure", "colored"],
    ["colored", "list", "figure"]
];

export const getName = (list, code) => list.find((item) => item.code === code).name;

/** 参加者番号(1から)で決まる、画面を使う順番 */
export const getOrder = (participant) => orders[(participant - 1) % orders.length];

/**
 * 進む順に並べた、画面の内容。questionsは、課題ごとの問題の番号で、
 * 1番目に使う画面の問題、2番目、3番目、練習の順に並ぶ。同じ番目の問題は、全員に共通になる
 * @param {{ order: Condition[], kinds: Kind[], count: number, hasPractice: boolean }} options
 */
export function buildSteps({ order, kinds: used, count, hasPractice })
{
    return order.flatMap((condition, block) => {
        const practice = hasPractice
            // 練習の課題は、画面ごとに交互にする
            ? [{ type: "question", condition, block, kind: used[block % used.length], number: order.length * count + block, isPractice: true }]
            : [];
        const questions = used.flatMap((kind) => Array.from({ length: count }, (_, i) => (
            { type: "question", condition, block, kind, number: block * count + i, isPractice: false })));
        return [{ type: "intro", condition, block }, ...practice, ...questions, { type: "rating", condition, block }];
    }).concat({ type: "final", condition: null, block: order.length });
}

/**
 * 正答率(0から1)と、でたらめに選んだときに期待される値
 * @param {Kind} kind
 * @param {number[]} chosen
 */
export function grade(kind, question, chosen)
{
    const correct = chosen.filter((value) => question.answers.includes(value)).length;
    if (kind === "reason") return { score: correct, chance: 1 / question.choices.length };
    // 見本とクエリ文書は選べない
    return { score: correct / pickCount, chance: question.answers.length / (question.nodes.length - 2) };
}

export const average = (values) => values.reduce((sum, value) => sum + value, 0) / values.length;

/** t分布の両側5%の点。正規分布の点からの展開で求める(自由度5以上で、誤差は0.3%以下) */
export function getCriticalT(freedom)
{
    const z = 1.959964;
    return z + (z ** 3 + z) / (4 * freedom)
        + (5 * z ** 5 + 16 * z ** 3 + 3 * z) / (96 * freedom ** 2)
        + (3 * z ** 7 + 19 * z ** 5 + 17 * z ** 3 - 15 * z) / (384 * freedom ** 3);
}

/** 信頼区間を表示する、最も少ない参加者の数 */
export const minParticipants = 6;

/** 平均と、95%信頼区間の幅の半分。人数が足りなければ、幅はnull */
export function summarize(values)
{
    const mean = average(values);
    if (values.length < minParticipants) return { mean, margin: null };
    const variance = values.reduce((sum, value) => sum + (value - mean) ** 2, 0) / (values.length - 1);
    return { mean, margin: getCriticalT(values.length - 1) * Math.sqrt(variance / values.length) };
}

/**
 * 参加者ごとの平均を、画面と課題ごとに並べる
 * @param {import("./types.js").UsabilitySession[]} sessions
 */
export function collect(sessions, kind, condition)
{
    return sessions.map(({ answers }) => {
        const own = answers.filter((answer) => answer.kind === kind && answer.condition === condition);
        return own.length === 0 ? null : {
            score: average(own.map(({ score }) => score)),
            seconds: average(own.map(({ seconds }) => seconds))
        };
    });
}
