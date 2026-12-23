import { expect, generate, openOptions, readDownload, sampleText, test, waitForGraph } from "./helpers.js";

const tabs = (page) => page.locator(".tab-list .tab-button").allTextContents();
const metricNames = (page) => page.locator("#box-quality .quality-metric-label").allTextContents();

test("元論文だけモードでは、論文の手法と評価指標だけを使う", async ({ page }) => {
    await page.goto("/paper.html");
    await expect(page.locator("#mode-links [aria-current=page]")).toHaveText("元論文だけ");
    expect(await tabs(page)).toEqual(["評価", "手法の比較", "ログ・実験"]);
    await openOptions(page);
    expect(await page.locator('input[name="visual"]').evaluateAll((items) => items.map((item) => item.value))).toEqual(["KK", "CE", "MDS", "SE"]);
    expect(await page.locator('input[name="graph"]').evaluateAll((items) => items.map((item) => item.value))).toEqual(["KNN", "MST", "HML"]);
    await expect(page.locator("#option-details input[type=checkbox], #ranking, #word-weights, #map-link")).toHaveCount(0);

    await page.fill("#query-text", sampleText);
    const request = await generate(page);
    expect(request).toMatchObject({ networkType: "KK", graphType: "KNN", searchNum: "100", removeOverlaps: false });
    for (const key of ["ranking", "weights", "keepAspect", "stableLayout", "distinctKeywords", "blendSimilarity", "weightedEdges", "splitTopics"]) {
        expect(request).not.toHaveProperty(key);
    }
    expect(await metricNames(page)).toEqual(["評価項目1", "評価項目2", "平均エッジ長", "対象サイズ"]);
    await expect(page.locator("#box-quality")).not.toContainText("論文外");
    await expect(page.locator("#quality-scatter .scatter-setting")).toHaveCount(3);

    // 論文の実験と同じ形の比較
    await page.click("#tab-compare");
    await page.click("#run-layout-comparison");
    await expect(page.locator("#layout-comparison .compare-graph")).toHaveCount(4);
    await expect(page.locator("#layout-comparison .is-warning")).toHaveCount(0);
    await page.click("#run-concentration");
    await expect(page.locator("#concentration")).toContainText("合計の半分に達するまで");

    // 一括の実験は、論文の48通りだけ
    await page.click("#tab-log");
    await expect(page.locator("#experiment-scopes")).toBeHidden();
    await page.uncheck("#experiment-save-zip");
    await expect(page.locator("#run-all-combinations")).toContainText("(48通り)");
    page.on("dialog", (dialog) => dialog.accept());
    await page.click("#run-all-combinations");
    await expect(page.locator("#generation-status")).toContainText("(48/48)", { timeout: 180_000 });
    const { data } = await readDownload(page, () => page.locator("#experiment-results").getByRole("button", { name: "CSVで保存" }).click());
    const lines = data.toString().replace("\ufeff", "").trim().split("\r\n");
    expect(lines[0]).toBe("文章,配置方法,グラフの種類,検索件数,cv,on,ノード数,エッジ数,乱数の種,所要時間（ミリ秒）");
    expect(lines).toHaveLength(49);
});

test("新規モードでは、追加した方法と指標だけを使う", async ({ page }) => {
    await page.goto("/new.html");
    expect(await tabs(page)).toEqual(["評価", "多数のクエリで比べる", "ログ・実験"]);
    await page.fill("#query-text", sampleText);
    const request = await generate(page);
    expect(request).toMatchObject({
        networkType: "KKCE", graphType: "KNN", searchNum: "100", ranking: "BM25", removeOverlaps: true, keepAspect: true,
        stableLayout: true, distinctKeywords: true, blendSimilarity: true, splitTopics: true
    });
    expect(await metricNames(page)).toEqual(["紛らわしい文書の数", "隠れた割合", "ストレス", "近傍の保存率", "エッジの交差数", "対象サイズ"]);
    await expect(page.locator("#box-quality .is-warning")).toHaveCount(0);

    // 設定を変えた図を、新しい指標の散布図で比べる
    await openOptions(page);
    await page.check('input[name="visual"][value="TFDP"]');
    await page.uncheck("#split-topics");
    expect(await generate(page)).toMatchObject({ networkType: "TFDP" });
    const scatter = page.locator("#quality-scatter .quality-scatter-svg");
    await expect(scatter).toHaveAttribute("aria-label", /横軸は紛らわしい文書の数、縦軸はストレス/);
    await expect(scatter.locator("g")).toHaveCount(2);

    // URLを開き直すと、外した設定も再現する
    await page.reload();
    await waitForGraph(page);
    await expect(page.locator('input[name="visual"][value="TFDP"]')).toBeChecked();
    await expect(page.locator("#split-topics")).not.toBeChecked();
    await expect(page.locator("#blend-similarity")).toBeChecked();
    await expect(page.locator("#ranking")).toHaveValue("BM25");

    // 一括の実験は、このモードの設定だけを組み合わせる
    await page.click("#tab-log");
    await expect(page.locator("#experiment-scopes label")).toHaveText(["配置方法、検索件数（8通り）", "このモードの設定をすべて（256通り）"]);
    await page.uncheck("#experiment-save-zip");
    page.on("dialog", (dialog) => dialog.accept());
    await page.click("#run-all-combinations");
    await expect(page.locator("#generation-status")).toContainText("(8/8)");
    await expect(page.locator("#experiment-results thead th")).toHaveText(["設定", "件数", "紛らわしい文書の数", "隠れた割合", "ストレス", "近傍の保存率", "エッジの交差数"]);
});

test("新規モードの多数のクエリでの比較は、有望な方法と基準だけを表示する", async ({ page }) => {
    await page.goto("/new.html");
    await page.click("#tab-study");
    await expect(page.locator("#study-graph")).toHaveCount(0);
    expect(await page.locator("#trial-kind option").evaluateAll((items) => items.map((item) => item.value)))
        .toEqual(["reading", "split", "layout", "damage", "stability", "links", "keywords", "search"]);
    await page.fill("#trial-count", "5");
    const rows = page.locator("#trial-result tbody tr");
    for (const [kind, count] of /** @type {[string, number][]} */ ([["reading", 7], ["layout", 3], ["stability", 4], ["links", 3]])) {
        await page.selectOption("#trial-kind", kind);
        await page.click("#run-trial");
        await expect(rows).toHaveCount(count);
        await expect(page.locator("#trial-status")).toHaveText("5件のクエリで測りました。");
    }
    await page.selectOption("#trial-kind", "layout");
    await page.click("#run-trial");
    await expect(page.locator("#trial-result thead th")).toHaveCount(6);
    // 基準の行は、論文の方法のまま
    await expect(page.locator("#trial-result")).toContainText("「ばねモデル法（KK、論文の推奨）」との差");
    // 近傍の保存率は、追加した2つの方法の方が高い
    const values = await rows.locator("td:nth-of-type(1)").evaluateAll((cells) => cells.map((cell) => parseFloat(cell.textContent)));
    expect(Math.min(values[1], values[2])).toBeGreaterThan(values[0]);
});

test("モードを切り替えると、文章を引き継ぎ、設定はそのモードの最初の値になる", async ({ page }) => {
    await page.goto("/");
    await page.fill("#query-text", sampleText);
    await openOptions(page);
    await page.check('input[name="visual"][value="SE"]');
    const click = (name) => () => page.locator("#mode-links").getByRole("link", { name, exact: true }).click();
    expect(await generate(page, click("元論文だけ"))).toMatchObject({ normalText: sampleText, networkType: "KK" });
    await expect(page).toHaveURL(/\/paper\.html#/);
    expect(await generate(page, click("新規"))).toMatchObject({ normalText: sampleText, networkType: "KKCE" });
    expect(await generate(page, click("全部入り"))).toMatchObject({ normalText: sampleText, networkType: "KK" });
    await expect(page.locator("#mode-links [aria-current=page]")).toHaveText("全部入り");

    // 検索対象の文書を使っているときは、文書の番号を引き継ぐ
    await page.goto("/#doc=100");
    await waitForGraph(page);
    expect(await generate(page, click("新規"))).toMatchObject({ excludeDocument: 100 });

    // 全部入りのURLの設定のうち、そのモードにないものは使わない
    await page.goto(`/paper.html#${new URLSearchParams({ visual: "TFDP", graph: "MKNN", num: "50", aspect: "keep", ranking: "BM25", exclude: "カメラ", text: sampleText })}`);
    await waitForGraph(page);
    await expect(page.locator("#option-summary")).toHaveText("KK・KNN・50件");
});
