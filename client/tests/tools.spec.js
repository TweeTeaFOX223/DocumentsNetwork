import { createRequire } from "node:module";
import { expect, openOptions, openWithGraph, readDownload, sampleText, test } from "./helpers.js";

const JSZip = createRequire(import.meta.url)("jszip");

test("評価を表示し、通信ログを保存できる", async ({ page }) => {
    await openWithGraph(page);
    const values = await page.locator("#box-quality .quality-metric-value").allTextContents();
    expect(values).toHaveLength(9);
    expect(values[3]).toMatch(/^100 \/ \d+$/);
    // 紛らわしい文書の数と、隠れた割合
    expect(values[4]).toMatch(/^\d+\.\d$/);
    expect(values[5]).toMatch(/^\d+\.\d%$/);
    await expect(page.locator("#box-quality .quality-scatter-svg circle")).not.toHaveCount(0);
    await page.click("#tab-log");
    const { name, data } = await readDownload(page, () => page.click("#save-latest-log"));
    expect(name).toMatch(/^network-log-latest-.+\.json$/);
    const log = JSON.parse(data.toString());
    expect(log.request.normalText).toBe(sampleText);
    expect(log.response.body.nodes).toHaveLength(100);
    expect(log.generation).toMatchObject({ search: "100件", ranking: "TFIDF", removeOverlaps: false, keepAspect: false, stableLayout: false, distinctKeywords: false, blendSimilarity: false });
});

test("シーケンス図を開いて閉じられる", async ({ page }) => {
    await page.goto("/");
    await page.click("#open-architecture-guide");
    await expect(page.locator("#architecture-sequence-mermaid svg")).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(page.locator("#architecture-modal")).toBeHidden();
    await expect(page.locator("#open-architecture-guide")).toBeFocused();
});

test("使い方を画面の中で読め、外部のページへのリンクはない", async ({ page }) => {
    await page.goto("/");
    await page.click("#open-usage-guide");
    await expect(page.locator("#usage-modal")).toContainText("基本の流れ");
    await expect(page.locator("#close-usage-guide")).toBeFocused();
    await page.keyboard.press("Escape");
    await expect(page.locator("#usage-modal")).toBeHidden();
    await expect(page.locator("#open-usage-guide")).toBeFocused();
    await expect(page.locator('a[href^="http"]')).toHaveCount(0);
});

test("全設定の実験を最後まで実行し、80通りの結果を保存する", async ({ page }) => {
    test.setTimeout(180_000);
    page.on("dialog", (dialog) => dialog.accept());
    await page.goto("/");
    await page.fill("#query-text", sampleText);
    await openOptions(page);
    await page.selectOption("#ranking", "BM25");
    await page.click("#tab-log");
    const download = page.waitForEvent("download", { timeout: 170_000 });
    const { name, data } = await readDownload(page, async () => {
        await page.click("#run-all-combinations");
        await download;
    });
    expect(name).toMatch(/^実験_入力した文章_.+\.zip$/);
    const zip = await JSZip.loadAsync(data);
    const files = Object.values(zip.files).filter((file) => !file.dir);
    const svg = files.filter((file) => file.name.endsWith("/graph.svg"));
    expect(svg).toHaveLength(80);
    expect(files.filter((file) => file.name.endsWith("/request-response-log.json"))).toHaveLength(80);
    expect(svg.every((file) => /^(SE|MDS|CE|KK|KKCE)_(MST|KNN|HML|MKNN)_\d+件_BM25_/.test(file.name))).toBe(true);
    const sample = svg.find((file) => file.name.startsWith("KK_KNN_50件"));
    expect((await sample.async("string")).match(/<circle /g)).toHaveLength(50);
    // 実験の後で保存するSVGには、最後に表示したグラフの条件が付く
    expect((await readDownload(page, () => page.click("#save-svg-view"))).name).toMatch(/^入力した文章_KKCE_MKNN_200件_BM25_/);
});

test("全設定の実験を途中で中止できる", async ({ page }) => {
    page.on("dialog", (dialog) => dialog.accept());
    await page.goto("/");
    await page.fill("#query-text", sampleText);
    await page.click("#tab-log");
    await page.click("#run-all-combinations");
    await page.click("#experiment-cancel-button");
    await expect(page.locator("#generation-status")).toHaveText("全設定の実験を中止しました。");
    await expect(page.locator("#generate-button")).toBeEnabled();
    await expect(page.locator("#experiment-progress-popup")).toBeHidden();
});

test("MermaidとJSZipは、使うときまで読み込まない", async ({ page }) => {
    const loaded = [];
    page.on("request", (request) => {
        if (request.url().endsWith(".min.js")) loaded.push(request.url().split("/").pop());
    });
    await openWithGraph(page);
    expect(loaded).toEqual([]);
    await page.locator("#open-architecture-guide").click();
    await expect(page.locator("#architecture-sequence-mermaid svg")).toBeVisible();
    expect(loaded).toEqual(["mermaid.min.js"]);
});

test("Mermaidを読み込めないときは理由を表示し、開き直すと読み込む", async ({ page }) => {
    await openWithGraph(page);
    await page.route("**/mermaid.min.js", (route) => route.abort());
    await page.locator("#open-architecture-guide").click();
    await expect(page.locator("#architecture-sequence-mermaid")).toContainText("必要なファイルを読み込めませんでした");
    await page.unroute("**/mermaid.min.js");
    await page.locator("#close-architecture-guide").click();
    await page.locator("#open-architecture-guide").click();
    await expect(page.locator("#architecture-sequence-mermaid svg")).toBeVisible();
});
