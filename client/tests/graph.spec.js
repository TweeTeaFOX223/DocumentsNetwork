import { changeGraphResponse, expect, generate, openWithGraph, readDownload, test } from "./helpers.js";

const zoom = (page) => page.locator("#view-zoom").textContent();

test("文書を選ぶと、内容とつながる文書を表示する", async ({ page }) => {
    await openWithGraph(page);
    const item = page.locator("#doc-panel-results .neighbor-item").first();
    const name = await item.getAttribute("title");
    await item.click();
    await expect(page.locator("#doc-tab-text")).toHaveAttribute("aria-selected", "true");
    await expect(page.locator("#doc-panel-text .doc-panel-title")).toHaveText(`選択中：${name}`);
    await expect(page.locator("#doc-panel-text .contribution-list li").first()).toBeAttached();
    await expect(page.locator("#box-network circle.is-selected")).toHaveCount(1);
    await expect(page.locator("#selection-announcement")).toContainText(name);
    await page.click("#doc-tab-neighbors");
    const neighbors = await page.locator("#doc-panel-neighbors .neighbor-item").count();
    expect(neighbors).toBeGreaterThan(0);
    await expect(page.locator("#box-network circle.is-active")).toHaveCount(neighbors + 1);
});

test("キーボードでノードを選び、拡大・縮小できる", async ({ page }) => {
    await openWithGraph(page);
    const graph = page.locator("#box-network svg");
    await graph.focus();
    await graph.press("ArrowRight");
    await expect(page.locator("#selection-announcement")).toContainText("クエリ文書");
    const start = await page.locator("#box-network circle.is-selected").getAttribute("data-node-id");
    const visited = new Set([start]);
    for (const key of ["ArrowLeft", "ArrowUp", "ArrowRight", "ArrowDown"]) {
        await graph.press(key);
        visited.add(await page.locator("#box-network circle.is-selected").getAttribute("data-node-id"));
    }
    expect(visited.size).toBeGreaterThan(1);
    await graph.press("Escape");
    await expect(page.locator("#box-network circle.is-selected")).toHaveCount(0);
    const initial = await zoom(page);
    await graph.press("+");
    expect(parseInt(await zoom(page), 10)).toBeGreaterThan(parseInt(initial, 10));
    await graph.press("0");
    expect(await zoom(page)).toBe(initial);
    await page.click("#zoom-out");
    expect(parseInt(await zoom(page), 10)).toBeLessThan(parseInt(initial, 10));
});

test("ホイールで拡大し、ドラッグで動かせる", async ({ page }) => {
    await openWithGraph(page);
    const group = page.locator("#box-network g.network-viewport");
    const box = await page.locator("#box-network").boundingBox();
    const initial = await zoom(page);
    await page.mouse.move(box.x + 12, box.y + 12);
    await page.mouse.wheel(0, -100);
    await expect(page.locator("#view-zoom")).not.toHaveText(initial);
    const before = await group.getAttribute("transform");
    await page.mouse.down();
    await page.mouse.move(box.x + 80, box.y + 60);
    await page.mouse.up();
    expect(await group.getAttribute("transform")).not.toBe(before);
});

test("凡例と本文の検索で、該当する文書を強調する", async ({ page }) => {
    await openWithGraph(page);
    const legend = page.locator("#box-category .legend-item").first();
    const [, count] = (await legend.textContent()).match(/:(\d+)$/);
    await legend.click();
    await expect(legend).toHaveAttribute("aria-pressed", "true");
    await expect(page.locator("#box-network circle.is-active")).toHaveCount(Number(count));
    await legend.click();
    await expect(page.locator("#box-network circle.is-active")).toHaveCount(0);
    // 全角と大文字でも、同じ文書が見つかる
    await page.fill("#graph-search", "android");
    const found = parseInt(await page.locator("#graph-search-count").textContent(), 10);
    expect(found).toBeGreaterThan(0);
    await expect(page.locator("#doc-panel-results .neighbor-item")).toHaveCount(found);
    await page.fill("#graph-search", "ＡＮＤＲＯＩＤ");
    await expect(page.locator("#graph-search-count")).toHaveText(`${found}件`);
});

test("重なったノードは、一覧から選べる", async ({ page }) => {
    await changeGraphResponse(page, ({ nodes }) => {
        for (const i of [3, 4]) Object.assign(nodes[i], { cx: nodes[2].cx, cy: nodes[2].cy });
    });
    await openWithGraph(page);
    await page.locator("#box-network .stack-badge").first().click();
    const popover = page.locator(".stack-popover");
    await expect(popover).toContainText("重なっている文書");
    await popover.locator("button").first().press("ArrowDown");
    await page.keyboard.press("Enter");
    await expect(popover).toHaveCount(0);
    await expect(page.locator("#box-network circle.is-selected")).toHaveCount(1);
});

test("ノードにカーソルを当てると概要を表示する", async ({ page }) => {
    await openWithGraph(page);
    await page.locator('#box-network circle[data-node-id="1"]').hover();
    await expect(page.locator(".graph-tooltip")).toContainText("クエリ文書");
});

test("表示設定を変えられる", async ({ page }) => {
    await openWithGraph(page);
    await page.click("#view-settings summary");
    await page.uncheck("#toggle-keyword-labels");
    await expect(page.locator("#box-network .keyword-label")).toHaveCount(0);
    const height = () => page.locator("#box-network g.network-viewport").evaluate((g) => g.getBBox().height);
    const stretched = await height();
    await page.uncheck("#toggle-vertical-stretch");
    expect(await height()).toBeLessThanOrEqual(stretched);
    const fill = await page.locator("#box-network circle").first().getAttribute("fill");
    await page.locator("#category-saturation-slider").fill("40");
    expect(await page.locator("#box-network circle").first().getAttribute("fill")).not.toBe(fill);
    await page.check('input[name="display-mode"][value="full"]');
    await expect(page.locator("#box-network-layout")).toHaveClass(/mode-full/);
    await page.keyboard.press("Escape");
    await expect(page.locator("#view-settings")).not.toHaveAttribute("open");
});

test("境界線を動かすと、グラフの幅と高さが変わる", async ({ page }) => {
    await openWithGraph(page);
    const drag = async (selector, dx, dy) => {
        const box = await page.locator(selector).boundingBox();
        await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
        await page.mouse.down();
        await page.mouse.move(box.x + box.width / 2 + dx, box.y + box.height / 2 + dy, { steps: 3 });
        await page.mouse.up();
    };
    const before = await page.locator("#box-network").boundingBox();
    const query = await page.locator("#template-query-document").boundingBox();
    await drag("#box-network-splitter", -120, 0);
    await drag("#box-network-height-splitter", 0, -100);
    await drag("#template-doc-splitter", 0, 60);
    const after = await page.locator("#box-network").boundingBox();
    expect(before.width - after.width).toBeGreaterThan(100);
    expect(before.height - after.height).toBeGreaterThan(80);
    expect((await page.locator("#template-query-document").boundingBox()).height).not.toBe(query.height);
    // 変えた高さは、生成し直しても保つ
    await generate(page);
    expect((await page.locator("#box-network").boundingBox()).height).toBe(after.height);
});

test("グラフをSVG、検索結果をCSVで保存できる", async ({ page }) => {
    await changeGraphResponse(page, ({ nodes }) => { nodes.find((node) => node.rank === 1).fileName = '=1+"1"'; });
    await openWithGraph(page);
    const svg = await readDownload(page, () => page.click("#save-svg-view"));
    expect(svg.name).toMatch(/^入力した文章_KK_KNN_100件_.+\.svg$/);
    expect(svg.data.toString().match(/<circle /g)).toHaveLength(100);
    // 絞り込んでいても、全件を保存する
    await page.fill("#graph-search", "android");
    const csv = await readDownload(page, () => page.click("#save-results-csv"));
    const rows = csv.data.toString().split("\r\n");
    expect(rows[0]).toBe("\uFEFF順位,文書名,類似度,説明語,似ている理由になった単語");
    expect(rows).toHaveLength(101);
    expect(rows[1]).toContain(`"'=1+""1"""`);
});

test("スマホの幅でも横にはみ出さない", async ({ page }) => {
    await page.setViewportSize({ width: 390, height: 844 });
    await openWithGraph(page);
    await page.click("#word-weights summary");
    expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBe(390);
});
