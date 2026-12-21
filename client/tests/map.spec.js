import { expect, sampleText, test, waitForGraph } from "./helpers.js";

async function openMap(page, path = "/map.html") {
    await page.goto(path);
    // 最初に全文書の配置を計算するため、CIのような遅い環境では時間がかかる
    await expect(page.locator("#map-loading")).toBeHidden({ timeout: 60_000 });
}

test("全文書の地図と評価を表示し、配置方法を切り替えられる", async ({ page }) => {
    await openMap(page);
    await expect(page.locator("#graph-info")).toContainText("文書7368件");
    await expect(page.locator("#legend button").first()).toBeVisible();
    const current = page.locator("#metrics-body tr.is-current");
    await expect(current).toContainText("t-FDP");
    await page.check('input[name="layout"][value="PMDS"]');
    await expect(current).toContainText("PivotMDS");
    await page.click("#zoom-in");
    await expect(page.locator("#view-zoom")).not.toHaveText("100%");
    await page.click("#reset-view");
    await expect(page.locator("#view-zoom")).toHaveText("100%");
});

test("話題で色分けし、検索すると凡例の選択を解除する", async ({ page }) => {
    await openMap(page);
    const groups = await page.locator("#legend").textContent();
    await page.check('input[name="color-mode"][value="topic"]');
    expect(await page.locator("#legend").textContent()).not.toBe(groups);
    await page.locator("#legend button").nth(2).click();
    const pressed = page.locator('#legend button[aria-pressed="true"]');
    await expect(pressed).toHaveCount(1);
    await page.fill("#query-text", sampleText);
    await page.click("#search-button");
    await expect(page.locator("#search-status")).toContainText("似ている文書100件");
    await expect(pressed).toHaveCount(0);
    await expect(page.locator("#result-list button")).toHaveCount(100);
});

test("選んだ文書から、検索結果の画面に移れる", async ({ page }) => {
    await openMap(page);
    await page.fill("#query-text", sampleText);
    await page.click("#search-button");
    const item = page.locator("#result-list button").first();
    await item.click();
    await expect(page.locator("#document-detail")).toContainText("話題：");
    const name = await page.locator("#document-detail .doc-name").textContent();
    await page.click("#document-detail a");
    await waitForGraph(page);
    await expect(page.locator("#generation-status")).toContainText(`「${name}」`);
});

test("スマホの幅でも横にはみ出さない", async ({ page }) => {
    await page.setViewportSize({ width: 390, height: 844 });
    await openMap(page);
    expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBe(390);
});
