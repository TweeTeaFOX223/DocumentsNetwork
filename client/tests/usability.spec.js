import { expect, readDownload, test } from "./helpers.js";
import { buildSteps, collect, getCriticalT, getOrder, grade, summarize } from "../js/usability-plan.js";

const dialog = "#usability-dialog";
const press = (page, name) => page.locator(dialog).getByRole("button", { name, exact: true }).click();

async function openUsability(page) {
    await page.goto("/");
    await page.click("#tab-usability");
}

/** 表示中の問題に答える。reasonは最初の選択肢、topicは画面で選べる最初の3件を選ぶ */
async function answer(page) {
    await press(page, "始める");
    const choices = page.locator(".usability-choices input");
    if (await choices.count() > 0) {
        await choices.first().check();
    } else {
        const items = page.locator(".usability-items .usability-item:not(.is-sample), .usability-figure circle:not(.is-sample, .is-query)");
        for (let i = 0; i < 3; i++) {
            // 図では丸が重なることがあるため、キーボードで選ぶ
            await items.nth(i).focus();
            await page.keyboard.press("Enter");
            await press(page, "この文書を選ぶ");
        }
        await expect(page.locator(".usability-picked")).toContainText("選んだ文書 3/3件");
    }
    await press(page, "回答する");
}

async function rate(page) {
    await page.locator('input[name="usability-ease"]').nth(4).check();
    await page.locator('input[name="usability-confidence"]').nth(2).check();
    await press(page, "次へ");
}

async function finish(page) {
    await page.locator('input[name="usability-preference"][value="figure"]').check();
    await page.fill("#usability-comment", "=感想, です");
    await press(page, "終了する");
    await expect(page.locator(dialog)).toBeHidden();
}

test("6人で、画面の順番の影響をそろえる", () => {
    const orders = [1, 2, 3, 4, 5, 6].map(getOrder);
    expect(new Set(orders.map(String)).size).toBe(6);
    expect(getOrder(7)).toEqual(getOrder(1));
    const count = (keys) => Object.values(Object.groupBy(keys, (key) => key)).map((list) => list.length);
    expect(count(orders.flatMap((order) => order.map((code, i) => `${code}${i}`)))).toEqual(Array(9).fill(2));
    expect(count(orders.flatMap(([a, b, c]) => [`${a}-${b}`, `${b}-${c}`]))).toEqual(Array(6).fill(2));

    // 同じ番目の問題は、画面の順番が違っても同じになり、練習を含めて重ならない
    const numbers = (order) => buildSteps({ order, kinds: ["topic", "reason"], count: 2, hasPractice: true })
        .filter(({ type }) => type === "question").map(({ kind, number }) => `${kind}${number}`);
    expect(numbers(orders[0])).toEqual(numbers(orders[3]));
    expect(new Set(numbers(orders[0])).size).toBe(15);
});

test("採点と、差の信頼区間を計算する", () => {
    const topic = { nodes: Array(100), answers: [3, 5, 8, 9, 10], choices: [] };
    expect(grade("topic", topic, [3, 8, 20]).score).toBeCloseTo(2 / 3);
    expect(grade("topic", topic, []).score).toBe(0);
    expect(grade("topic", topic, [3]).chance).toBeCloseTo(5 / 98);
    expect(grade("reason", { choices: ["a", "b", "c", "d"], answers: [2] }, [2])).toEqual({ score: 1, chance: 0.25 });
    // t分布表の値
    for (const [freedom, value] of [[5, 2.571], [11, 2.201], [17, 2.110], [35, 2.030]]) {
        expect(Math.abs(getCriticalT(freedom) / value - 1)).toBeLessThan(0.003);
    }
    expect(summarize([1, 2, 3]).margin).toBeNull();
    const { mean, margin } = summarize([1, 2, 3, 4, 5, 6]);
    expect(mean).toBe(3.5);
    expect(margin).toBeCloseTo(1.963, 1);
    const answers = [{ kind: "topic", condition: "list", score: 1, seconds: 10 }, { kind: "topic", condition: "list", score: 0, seconds: 30 }];
    expect(collect([{ answers }, { answers: [] }], "topic", "list")).toEqual([{ score: 0.5, seconds: 20 }, null]);
});

test("お試しを最後まで解くと、結果を表示し、CSVで保存できる", async ({ page }) => {
    await openUsability(page);
    await expect(page.locator("#usability-result")).toBeHidden();
    await page.evaluate(() => { Math.random = () => 0; });
    await page.click("#usability-trial");
    for (const [i, name] of ["一覧", "色分けした一覧", "図"].entries()) {
        await expect(page.locator(".usability-card h3")).toHaveText(`${i + 1}つ目の画面：${name}`);
        await press(page, "次へ");
        await expect(page.locator("#usability-progress")).toHaveText(`${2 * i + 1}/6問`);
        await answer(page);
        await answer(page);
        await rate(page);
    }
    await finish(page);

    const result = page.locator("#usability-result");
    await expect(result.locator("tbody tr")).toHaveCount(6);
    await expect(result).toContainText("お試し1件");
    // お試しは、本番の集計に入れない
    await expect(result).toContainText("本番の記録がたまると");
    await expect(page.locator("#save-all-logs")).toHaveText("すべてのログを保存 (0)");

    const answers = await readDownload(page, () => result.getByRole("button", { name: "回答をCSVで保存" }).click());
    expect(answers.name).toMatch(/^人による比較_回答_.+\.csv$/);
    expect(answers.data.toString().trim().split("\r\n")).toHaveLength(7);
    const ratings = await readDownload(page, () => result.getByRole("button", { name: "評価をCSVで保存" }).click());
    const lines = ratings.data.toString().trim().split("\r\n");
    expect(lines).toHaveLength(4);
    expect(lines[1]).toMatch(/一覧,5,3,図,"'=感想, です"$/);

    // 記録は、読み込み直しても残る。消すときは確認する
    await page.reload();
    await page.click("#tab-usability");
    await expect(result).toContainText("記録は1件です");
    page.once("dialog", (box) => box.accept());
    await result.getByRole("button", { name: "記録をすべて消す" }).click();
    await expect(result).toBeHidden();
});

test("画面から、答えの手がかりになる情報を除く", async ({ page }) => {
    await openUsability(page);
    await page.evaluate(() => { Math.random = () => 0.2; });
    await page.click("#usability-trial");
    await press(page, "次へ");
    await press(page, "始める");
    // 色分けした一覧。付属のデータの文書名には、分類が入っている
    await expect(page.locator(".usability-item")).toHaveCount(99);
    expect(await page.locator(dialog).innerHTML()).not.toMatch(/(sports-watch|movie-enter|it-life-hack|kaden-channel|dokujo-tsushin|topic-news|livedoor-homme|smax|peachy)-\d/);
    const legend = await page.locator(".usability-legend > span").allTextContents();
    const words = legend.filter((word) => word !== "そのほか");
    expect(words.join()).not.toMatch(/\d+件|:\d/);
    // 文字の順なので、件数の多い順番は分からない(サーバーと同じ、UTF-8の順で比べる)
    expect(words).toEqual([...words].sort((a, b) => Buffer.compare(Buffer.from(a), Buffer.from(b))));

    await page.locator(".usability-items .sub-button").first().click();
    await expect(page.locator(".usability-item")).toHaveCount(10);
    await press(page, "すべての検索結果に戻る");
    await expect(page.locator(".usability-item")).toHaveCount(99);

    // 中断すると、集計に入らない
    page.once("dialog", (box) => box.dismiss());
    await page.keyboard.press("Escape");
    await expect(page.locator(dialog)).toBeVisible();
    page.once("dialog", (box) => box.accept());
    await press(page, "中断");
    await expect(page.locator(dialog)).toBeHidden();
    await expect(page.locator("#usability-status")).toHaveText("中断しました。");
});

test("本番は練習から始まり、時間切れを記録し、同じ参加者番号を断る", async ({ page }) => {
    await page.clock.install();
    await openUsability(page);
    await page.click("#usability-settings summary");
    await page.fill("#usability-count", "1");
    await page.fill("#usability-participant", "3");
    await page.click("#usability-start");
    for (const name of ["図", "一覧", "色分けした一覧"]) {
        await expect(page.locator(".usability-card h3")).toContainText(name);
        await press(page, "次へ");
        await expect(page.locator("#usability-title")).toHaveText(`練習（${name}）`);
        await answer(page);
        await expect(page.locator(".usability-card h3")).toHaveText("練習の結果");
        await press(page, "次へ");

        await press(page, "始める");
        await page.clock.fastForward(181_000);
        await expect(page.locator(".usability-card h3")).toHaveText("制限時間になりました");
        await press(page, "次へ");
        await press(page, "始める");
        await press(page, "わからない");
        await rate(page);
    }
    await finish(page);
    await expect(page.locator("#usability-status")).toHaveText("参加者番号3の記録を保存しました。");
    await expect(page.locator("#usability-participant")).toHaveValue("4");

    const result = page.locator("#usability-result");
    await expect(result).toContainText("本番の記録：1人");
    await expect(result.locator("table").first().locator("tbody tr")).toHaveCount(6);
    await expect(result.locator("table").first().locator("tbody tr").first()).toContainText("180.0秒");
    await expect(result).toContainText("6人以上になると表示します");
    const { data } = await readDownload(page, () => result.getByRole("button", { name: "回答をCSVで保存" }).click());
    // 練習は記録しない
    const lines = data.toString().trim().split("\r\n");
    expect(lines).toHaveLength(7);
    expect(lines.filter((line) => line.includes("時間切れ"))).toHaveLength(3);

    await page.fill("#usability-participant", "3");
    await page.click("#usability-start");
    await expect(page.locator("#usability-status")).toHaveText("参加者番号3の記録は、すでにあります。別の番号にしてください。");
    await expect(page.locator(dialog)).toBeHidden();
});
