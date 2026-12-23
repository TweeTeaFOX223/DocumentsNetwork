import { expect, readDownload, test } from "./helpers.js";

async function openTrial(page, kind, count) {
    await page.goto("/");
    await page.click("#tab-study");
    await page.selectOption("#trial-kind", kind);
    await page.fill("#trial-count", String(count));
}

test("検索対象から作ったクエリで、読み方を比べる", async ({ page }) => {
    await openTrial(page, "reading", 12);
    await expect(page.locator("#trial-topics")).toBeVisible();
    await expect(page.locator("#trial-ranking")).toBeHidden();
    const requests = [];
    page.on("request", (request) => {
        if (request.url().endsWith("/api/trial")) requests.push(request.postDataJSON());
    });
    await page.click("#run-trial");
    await expect(page.locator("#trial-status")).toHaveText("12件のクエリで測りました。");
    expect(requests.map(({ kind, topics, offset, count }) => [kind, topics, offset, count])).toEqual([["reading", 2, 0, 10], ["reading", 2, 10, 2]]);

    const result = page.locator("#trial-result");
    await expect(result.locator("thead th")).toHaveCount(7);
    await expect(result.locator("tbody tr")).toHaveCount(11);
    const row = (name) => result.locator("tbody tr").filter({ has: page.getByRole("rowheader", { name, exact: true }) });
    // 最も少ない話題の件数は、話題ごとの検索の方が多い
    const least = async (name) => parseFloat(await row(name).locator("td").nth(1).textContent());
    expect(await least("話題ごとに検索＋「似た文書」ボタン")).toBeGreaterThan(await least("普通の一覧"));
    await expect(row("参考：正しい区切りで検索＋ボタン").locator(".is-best")).toHaveCount(0);
    await expect(result).toContainText("順位の相関");

    const { name, data } = await readDownload(page, () => result.getByRole("button", { name: "CSVで保存" }).click());
    expect(name).toMatch(/^検証_reading_.+\.csv$/);
    expect(data.toString().trim().split("\r\n")).toHaveLength(1 + 11 * 6);
    // 検索の通信ログには影響しない
    await expect(page.locator("#save-all-logs")).toHaveText("すべてのログを保存 (0)");

    // 話題が1つのときは、話題を前提にする方法を表示しない
    await page.selectOption("#trial-topics", "1");
    await page.fill("#trial-count", "5");
    await page.click("#run-trial");
    await expect(result.locator("tbody tr")).toHaveCount(9);
    await expect(result.locator("caption")).toContainText("話題1個");
});

test("実験の種類ごとに、結果の表を表示する", async ({ page }) => {
    await openTrial(page, "layout", 5);
    const status = page.locator("#trial-status");
    const tables = page.locator("#trial-result table");
    await page.click("#run-trial");
    await expect(status).toHaveText("5件のクエリで測りました。");
    await expect(tables).toHaveCount(2);
    await expect(tables.nth(1).locator("caption")).toContainText("最も良かったクエリの割合");
    // cvが最も良いのは、ばねモデル法
    await expect(tables.nth(1).locator("tbody tr").nth(3).locator("td").nth(6)).toHaveText("100.0%");

    for (const [kind, rows] of /** @type {[string, number][]} */ ([["split", 4], ["methods", 5], ["damage", 5], ["stability", 6], ["links", 4], ["keywords", 3], ["search", 2], ["concentration", 2]])) {
        await page.selectOption("#trial-kind", kind);
        await page.click("#run-trial");
        await expect(tables).toHaveCount(1);
        await expect(tables.locator("tbody tr")).toHaveCount(rows);
        await expect(page.locator("#run-trial")).toBeEnabled();
        await expect(status).toContainText("件のクエリで測りました。");
    }
});

test("途中で中止でき、誤った入力は理由を表示する", async ({ page }) => {
    await openTrial(page, "links", 0);
    const status = page.locator("#trial-status");
    await page.click("#run-trial");
    await expect(status).toHaveText("クエリの数は、1から1000までの整数にしてください。");
    let count = 0;
    await page.route("**/api/trial", async (route) => {
        if (++count <= 1) await route.continue();
    });
    await page.fill("#trial-count", "30");
    await page.click("#run-trial");
    await expect(status).toHaveText("10/30件のクエリを計算しました…");
    await page.click("#cancel-trial");
    await expect(status).toHaveText("中止しました（10件のクエリを計算済み）。");
    await expect(page.locator("#trial-result")).toContainText("10件のクエリの平均です");
    await expect(page.locator("#run-trial")).toBeEnabled();
});

test("検索対象のデータから共起ネットワークを作って描く", async ({ page }) => {
    await page.goto("/");
    await page.click("#tab-study");
    await page.selectOption("#study-graph", "@words");
    await expect(page.locator("#study-own")).toBeHidden();
    for (const code of ["CE", "SGD", "KKCE"]) await page.uncheck(`#study-method-${code}`);
    await page.click("#run-study");
    await expect(page.locator("#study-status")).toHaveText("2種類の配置方法を計算しました。");
    await expect(page.locator("#study-result")).toContainText("検索対象のデータの共起ネットワーク");
    expect(await page.locator("#study-result .compare-graph").first().locator("circle").count()).toBeGreaterThan(30);
});
