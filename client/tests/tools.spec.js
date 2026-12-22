import { createRequire } from "node:module";
import { expect, generate, openOptions, openWithGraph, readDownload, sampleText, test } from "./helpers.js";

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
    const [head, ...rows] = (await zip.file("実験の結果.csv").async("string")).trim().split("\r\n");
    expect(head).toContain("文章,配置方法,グラフの種類,検索件数,検索方法");
    expect(rows).toHaveLength(80);
    expect(rows.every((row) => row.includes(",BM25,"))).toBe(true);
    // 実験の後で保存するSVGには、最後に表示したグラフの条件が付く
    expect((await readDownload(page, () => page.click("#save-svg-view"))).name).toMatch(/^入力した文章_KKCE_MKNN_200件_BM25_/);
});

/** 図の応答を、最初の1件だけサーバーから受け取り、あとは同じ応答を返して、送った内容を window.sentGraphs に残す */
async function reuseGraphResponse(page) {
    await page.addInitScript(() => {
        const original = window.fetch;
        const sent = window.sentGraphs = [];
        let first;
        window.fetch = async (path, init) => {
            if (path !== "./api/graph") return original(path, init);
            sent.push(init.body);
            first ??= original(path, init).then((response) => response.text());
            return new Response(await first, { headers: { "Content-Type": "application/json" } });
        };
    });
}

test("全設定の実験は、ZIPを保存せずに、結果を散布図と表とCSVで確かめられる", async ({ page }) => {
    page.on("dialog", (dialog) => dialog.accept());
    const downloads = [];
    page.on("download", (download) => downloads.push(download.suggestedFilename()));
    await reuseGraphResponse(page);
    await page.goto("/");
    await page.fill("#query-text", sampleText);
    await page.click("#tab-log");
    await expect(page.locator("#run-all-combinations")).toHaveText("入力中のクエリ文書で全設定の実験(80通り)を実行してZIP保存");
    await page.uncheck("#experiment-save-zip");
    await expect(page.locator("#run-all-combinations")).toHaveText("入力中のクエリ文書で全設定の実験(80通り)を実行");
    await page.click("#run-all-combinations");
    await expect(page.locator("#generation-status")).toHaveText("全設定の実験が完了しました (80/80)", { timeout: 60_000 });
    expect(downloads).toEqual([]);
    await expect(page.locator("#save-all-logs")).toHaveText("すべてのログを保存 (80)");

    const results = page.locator("#experiment-results");
    await expect(results.locator(".quality-scatter-svg g")).toHaveCount(80);
    // 値が2種類以上ある設定(配置方法5、グラフの種類4、検索件数4)の平均
    await expect(results.locator("tbody tr")).toHaveCount(13);
    const { name, data } = await readDownload(page, () => results.getByRole("button", { name: "CSVで保存" }).click());
    expect(name).toMatch(/^実験の結果_/);
    expect(data.toString("utf8").trim().split("\r\n")).toHaveLength(81);
});

test("論文外の設定まで含めて、すべての組み合わせを1回ずつ試す", async ({ page }) => {
    test.setTimeout(180_000);
    page.on("dialog", (dialog) => dialog.accept());
    await reuseGraphResponse(page);
    await page.goto("/");
    await page.fill("#query-text", sampleText);
    await page.click("#tab-log");
    await page.uncheck("#experiment-save-zip");
    await page.check('input[name="experiment-scope"][value="all"]');
    // テストのサーバーでは、意味を使う検索方法は使えない
    await expect(page.locator("#run-all-combinations")).toContainText("(5,120通り)");
    await expect(page.locator("#experiment-plan")).toContainText("検索方法2（TF-IDF、BM25）");
    await page.click("#run-all-combinations");
    await expect(page.locator("#generation-status")).toHaveText("全設定の実験が完了しました (5,120/5,120)", { timeout: 170_000 });
    const sent = await page.evaluate(() => window.sentGraphs);
    expect(sent).toHaveLength(5120);
    expect(new Set(sent).size).toBe(5120);
    for (const key of ["blendSimilarity", "keepAspect", "stableLayout", "removeOverlaps", "distinctKeywords"]) {
        expect(sent.filter((body) => JSON.parse(body)[key] === true)).toHaveLength(2560);
    }
    expect(sent.filter((body) => JSON.parse(body).ranking === "BM25")).toHaveLength(2560);
    // 応答のデータが大きいため、通信ログには最後に表示した図だけを残す
    await expect(page.locator("#save-all-logs")).toHaveText("すべてのログを保存 (1)");
    await expect(page.locator("#experiment-results .quality-scatter-svg g")).toHaveCount(5120);
    await expect(page.locator("#experiment-results tbody tr")).toHaveCount(25);
});

test("論文の方法だけを選ぶと、論文外の設定を使わずに48通りを試す", async ({ page }) => {
    page.on("dialog", (dialog) => dialog.accept());
    await reuseGraphResponse(page);
    await page.goto("/");
    await page.fill("#query-text", sampleText);
    // 詳しい設定で論文外の設定を選んでいても、使わない
    await openOptions(page);
    await page.check("#keep-aspect");
    await page.selectOption("#ranking", "BM25");
    await page.click("#tab-log");
    await page.uncheck("#experiment-save-zip");
    await page.check('input[name="experiment-scope"][value="paper"]');
    await expect(page.locator("#run-all-combinations")).toHaveText("入力中のクエリ文書で全設定の実験(48通り)を実行");
    await page.click("#run-all-combinations");
    await expect(page.locator("#generation-status")).toHaveText("全設定の実験が完了しました (48/48)", { timeout: 60_000 });
    const sent = (await page.evaluate(() => window.sentGraphs)).map((body) => JSON.parse(body));
    expect(new Set(sent.map(({ networkType, graphType, searchNum }) => `${networkType}_${graphType}_${searchNum}`)).size).toBe(48);
    expect(new Set(sent.map(({ networkType }) => networkType))).toEqual(new Set(["SE", "MDS", "CE", "KK"]));
    expect(new Set(sent.map(({ graphType }) => graphType))).toEqual(new Set(["MST", "KNN", "HML"]));
    // 論文の方法から変えていない条件は、送らない
    expect(sent.every((body) => !body.removeOverlaps && !("keepAspect" in body) && !("ranking" in body) && !("weights" in body))).toBe(true);
});

test("散布図の凡例で、設定ごとの色分けと絞り込みができる", async ({ page }) => {
    await openWithGraph(page);
    await openOptions(page);
    await page.check("#keep-aspect");
    await page.check('input[name="graph"][value="MST"]');
    await generate(page);
    const scatter = page.locator("#quality-scatter");
    const points = scatter.locator(".quality-scatter-svg g");
    const aspect = scatter.getByRole("group", { name: "縦横比を保つ" });
    const isolated = scatter.getByRole("group", { name: "図の形を安定させる" });
    await expect(points).toHaveCount(2);
    await expect(scatter.getByRole("group", { name: "グラフの種類" })).toContainText("最小全域木(MST)");
    await expect(points.last().locator("title")).toContainText("ばねモデル法(KK) / 最小全域木(MST) / 100件 / 縦横比を保つ");
    // すべての図で同じ設定は、値だけを表示する
    await expect(isolated).toContainText("なし");
    await expect(isolated.getByRole("button")).toHaveCount(0);

    await expect(aspect.locator("svg")).toHaveCount(0);
    await scatter.getByLabel("点の色と形で分ける設定").selectOption("縦横比を保つ");
    await expect(aspect.locator("svg")).toHaveCount(2);
    const fills = await points.evaluateAll((items) => items.map((item) => item.lastElementChild.getAttribute("fill")));
    expect(new Set(fills).size).toBe(2);

    await aspect.getByRole("button", { name: "あり" }).click();
    await expect(points).toHaveCount(1);
    await expect(aspect.getByRole("button", { name: "あり" })).toBeFocused();
    // 生成し直しても、色分けと絞り込みを引き継ぐ
    await page.uncheck("#keep-aspect");
    await generate(page);
    await expect(points).toHaveCount(2);
    await expect(aspect.locator("svg")).toHaveCount(2);
    await scatter.getByRole("button", { name: "絞り込みを解除" }).click();
    await expect(points).toHaveCount(3);
});

test("全設定の実験を途中で中止できる", async ({ page }) => {
    page.on("dialog", (dialog) => dialog.accept());
    await page.goto("/");
    await page.fill("#query-text", sampleText);
    await page.click("#tab-log");
    await page.click("#run-all-combinations");
    await expect(page.locator("#experiment-progress-message")).toContainText(/進捗: ([5-9]|\d\d)\/80/);
    await page.click("#experiment-cancel-button");
    await expect(page.locator("#generation-status")).toHaveText("全設定の実験を中止しました。");
    await expect(page.locator("#generate-button")).toBeEnabled();
    await expect(page.locator("#experiment-progress-popup")).toBeHidden();
    // 中止するまでの結果は、一部だけであることを示して表示する
    await expect(page.locator("#experiment-results .is-warning")).toContainText("80通りのうち");
    expect(await page.locator("#experiment-results .quality-scatter-svg g").count()).toBeGreaterThanOrEqual(5);
});

test("Mermaidは、使うときまで読み込まない", async ({ page }) => {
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
