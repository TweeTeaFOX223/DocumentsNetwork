import { expect, readDownload, test } from "./helpers.js";

async function openStudy(page) {
    await page.goto("/");
    await page.click("#tab-study");
    await expect(page.locator("#study-graph")).toHaveValue("lesmis");
}

test("公開グラフを配置方法ごとに描き、評価を並べる", async ({ page }) => {
    await openStudy(page);
    await expect(page.locator("#study-graph option")).toHaveCount(12);
    await page.click("#run-study");
    await expect(page.locator("#study-status")).toHaveText("5種類の配置方法を計算しました。");
    await expect(page.locator("#study-result figcaption")).toHaveText([/^ばねモデル法/, /^ばねモデル＋CE混合/, /^クロスエントロピー法/, /^ストレス最小化法/, /^t-FDP/]);
    for (const graph of await page.locator("#study-result .compare-graph").all()) {
        await expect(graph.locator("circle")).toHaveCount(77);
        await expect(graph.locator("line")).toHaveCount(254);
    }
    const rows = page.locator("#study-result tbody tr");
    await expect(rows).toHaveCount(7);
    await expect(rows.last().locator("th")).toHaveText("t-FDP（作者が公開している配置）");
    const preserved = (await rows.locator("td:nth-child(2)").allTextContents()).map(Number);
    expect(preserved[1]).toBeGreaterThan(preserved[0]);
    // 太字は、列の中で最も良い値だけに付ける
    const best = await page.locator("#study-result td.is-best:nth-child(2)").allTextContents();
    expect(best.map(Number)).toEqual(best.map(() => Math.max(...preserved)));

    // 同じ点と、線で結ばれた点を、すべての図で強調する
    await page.locator("#study-result .compare-graph circle").first().hover({ force: true });
    await expect(page.locator("#study-result circle.is-focus")).toHaveCount(5);

    const { name, data } = await readDownload(page, () => page.click("#study-result button"));
    expect(name).toMatch(/^追加の検討_.+\.csv$/);
    expect(data.toString().trim().split("\r\n")).toHaveLength(8);
    // 検索の通信ログには影響しない
    await expect(page.locator("#save-all-logs")).toHaveText("すべてのログを保存 (0)");
});

test("自分のグラフを入力でき、誤りは理由を表示する", async ({ page }) => {
    await openStudy(page);
    await expect(page.locator("#study-own")).toBeHidden();
    await page.selectOption("#study-graph", "");
    const status = page.locator("#study-status");
    await page.click("#run-study");
    await expect(status).toHaveText("線の一覧を入力してください。");
    await page.fill("#study-edges", "東京,大阪\n大阪");
    await page.click("#run-study");
    await expect(status).toContainText("2行目に、結ぶ2つの点の名前がありません");
    await expect(page.locator("#study-result")).toBeHidden();

    await page.fill("#study-edges", "東京,大阪\n大阪,京都\n京都,東京\n京都,奈良\n札幌,函館");
    for (const code of ["CE", "SGD", "TFDP"]) await page.uncheck(`#study-method-${code}`);
    await page.click("#run-study");
    await expect(status).toHaveText("2種類の配置方法を計算しました。");
    await expect(page.locator("#study-result")).toContainText("2個の点を除き");
    const titles = await page.locator("#study-result .compare-graph").first().locator("circle title").allTextContents();
    expect(titles.sort()).toEqual(["京都", "大阪", "奈良", "東京"]);
});

test("計算を途中で中止すると、そこまでの結果を表示する", async ({ page }) => {
    await openStudy(page);
    let count = 0;
    await page.route("**/api/study", async (route) => {
        if (++count <= 1) await route.continue();
    });
    await page.click("#run-study");
    await expect(page.locator("#study-status")).toContainText("2/5");
    await page.click("#cancel-study");
    await expect(page.locator("#study-status")).toHaveText("中止しました（5種類のうち1種類を計算済み）。");
    await expect(page.locator("#study-result .compare-graph")).toHaveCount(1);
    await expect(page.locator("#run-study")).toBeEnabled();
});
