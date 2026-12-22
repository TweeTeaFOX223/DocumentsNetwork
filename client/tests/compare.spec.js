import { expect, openOptions, openWithGraph, readDownload, sampleText, test } from "./helpers.js";

async function openCompare(page) {
    await page.goto("/");
    await page.click("#tab-compare");
}

const parseCsv = (data) => data.toString().replace(/^\uFEFF/, "").trim().split("\r\n").map((line) => line.split(","));

test("入力した文章の図を、4種類の配置方法で並べる", async ({ page }) => {
    await openWithGraph(page);
    const shown = await page.locator("#box-quality .quality-metric-value").allTextContents();
    await page.click("#tab-compare");
    await page.click("#run-layout-comparison");
    await expect(page.locator("#compare-status")).toHaveText("配置方法の比較：1件の文章を計算しました。");
    const captions = page.locator(".compare-graph figcaption");
    await expect(captions).toHaveText([/^スペクトラル法\(SE\)/, /^多次元尺度法\(MDS\)/, /^クロスエントロピー法\(CE\)/, /^ばねモデル法\(KK\)/]);
    for (const graph of await page.locator(".compare-graph").all()) await expect(graph.locator("circle")).toHaveCount(100);
    // 乱数の種が同じなので、上に表示中の図の評価と同じ値になる
    await expect(captions.last()).toContainText(`cv ${shown[0]}　on ${shown[1]}`);
    await expect(page.locator("#layout-comparison .is-warning")).toHaveCount(0);
    // 表示中の図と通信ログには影響しない
    await expect(page.locator("#box-network circle")).toHaveCount(100);
    await expect(page.locator("#save-all-logs")).toHaveText("すべてのログを保存 (1)");
});

test("無作為に選んだ文書で配置方法を比べ、CSVに保存する", async ({ page }) => {
    await openCompare(page);
    await openOptions(page);
    await page.check('input[name="num-k"][value="50"]');
    await page.check("#remove-overlaps");
    await page.check('input[name="compare-source"][value="random"]');
    await page.fill("#compare-count", "3");
    const requests = [];
    page.on("request", (request) => {
        if (request.url().endsWith("/api/graph")) requests.push(request.postDataJSON());
    });
    await page.click("#run-layout-comparison");
    await expect(page.locator("#compare-status")).toHaveText("配置方法の比較：3件の文章を計算しました。");
    expect(requests).toHaveLength(12);
    expect(new Set(requests.map((request) => request.excludeDocument)).size).toBe(3);
    expect(requests.every((request) => request.searchNum === "50" && request.removeOverlaps)).toBe(true);
    await expect(page.locator("#layout-comparison .is-warning")).toContainText("配置後に重なりを除去");
    await expect(page.locator("#layout-comparison .quality-scatter-svg g")).toHaveCount(12);
    const first = await page.locator(".compare-graph circle title").first().textContent();
    await page.selectOption("#compare-graph-text", "2");
    expect(await page.locator(".compare-graph circle title").first().textContent()).not.toBe(first);

    const { name, data } = await readDownload(page, () => page.click("#layout-comparison button"));
    expect(name).toMatch(/^配置方法の比較_.+\.csv$/);
    const rows = parseCsv(data);
    expect(rows).toHaveLength(13);
    expect(rows[1].slice(2, 5)).toEqual(["SE", "KNN", "50"]);
    expect(rows[1][10]).toBe("配置後に重なりを除去");

    // 2つの比較には同じ文章を使い、「選び直す」を押すと変わる
    const names = rows.slice(1).filter((_, i) => i % 4 === 0).map((row) => row[0]);
    const concentration = async () => {
        await page.click("#run-concentration");
        await expect(page.locator("#compare-status")).toHaveText("単語の集まり方の比較：3件の文章を計算しました。");
        return page.locator("#concentration details tbody th").allTextContents();
    };
    expect(await concentration()).toEqual(names);
    await page.click("#compare-reshuffle");
    expect(await concentration()).not.toEqual(names);
});

test("研究の手法では、比較法より少ない単語に割合が集まる", async ({ page }) => {
    await openCompare(page);
    await page.fill("#query-text", sampleText);
    await page.click("#run-concentration");
    const half = page.locator("#concentration tbody tr").filter({ has: page.getByText("50%", { exact: true }) }).locator("td");
    await expect(half).toHaveCount(2);
    const [proposed, baseline] = (await half.allTextContents()).map((text) => parseInt(text, 10));
    expect(proposed).toBeLessThan(20);
    expect(baseline).toBeGreaterThan(proposed * 5);
    await expect(page.locator("#concentration svg polyline")).toHaveCount(2);
    await page.locator("#concentration .concentration-plot svg").hover();
    await expect(page.locator(".concentration-tooltip")).toContainText("研究の手法：");
    const { data } = await readDownload(page, () => page.click("#concentration button"));
    expect(parseCsv(data)[1].slice(2, 5)).toEqual(["100", "100", "1"]);
});

test("使う文章がないときと、計算できない文章は理由を表示する", async ({ page }) => {
    await openCompare(page);
    const status = page.locator("#compare-status");
    await page.click("#run-layout-comparison");
    await expect(status).toContainText("文章を入力するか");
    await page.check('input[name="compare-source"][value="random"]');
    await page.fill("#compare-count", "21");
    await page.click("#run-layout-comparison");
    await expect(status).toHaveText("文章の数は、1から20までの整数にしてください。");
    await page.check('input[name="compare-source"][value="files"]');
    await page.click("#run-layout-comparison");
    await expect(status).toHaveText("比較に使うファイルを選んでください。");
    const file = (name, text) => ({ name, mimeType: "text/plain", buffer: Buffer.from(text) });
    await page.setInputFiles("#compare-files", [file("a.txt", sampleText), file("b.txt", "asdfqwer")]);
    await page.click("#run-concentration");
    await expect(status).toHaveText("単語の集まり方の比較：2件のうち1件は計算できませんでした。「b.txt」クエリ文書と共通する単語を持つ文書が見つかりませんでした。");
    await expect(page.locator("#concentration details tbody th")).toHaveText(["a.txt"]);
});

test("比較を途中で中止すると、そこまでの結果を表示する", async ({ page }) => {
    await openCompare(page);
    let count = 0;
    // 2件目の計算を終わらせず、必ず途中で中止する
    await page.route("**/api/graph", async (route) => {
        if (++count <= 4) await route.continue();
    });
    await page.check('input[name="compare-source"][value="random"]');
    await page.click("#run-layout-comparison");
    await expect(page.locator("#compare-status")).toContainText("2/8件目");
    await page.click("#cancel-comparison");
    await expect(page.locator("#compare-status")).toHaveText("配置方法の比較を中止しました（8件のうち1件を計算済み）。");
    await expect(page.locator(".compare-graph")).toHaveCount(4);
    await expect(page.locator("#run-layout-comparison")).toBeEnabled();
});
