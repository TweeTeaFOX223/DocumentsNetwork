import { test as base, expect } from "@playwright/test";

export { expect };

/** 画面のJavaScriptで、処理されないエラーが起きたら失敗にする */
export const test = base.extend({
    page: async ({ page }, use) => {
        const errors = [];
        page.on("pageerror", (error) => errors.push(error.message));
        await use(page);
        expect(errors).toEqual([]);
    }
});

export const sampleText = "新しいスマートフォンが発売された。カメラの性能が上がり、バッテリーの持ちも良くなった。価格は前のモデルより安い。";

/** グラフの生成が終わるまで待つ */
export async function waitForGraph(page) {
    await expect(page.locator("#generation-status")).toContainText("生成済み");
    await expect(page.locator("#generate-button")).toBeEnabled();
}

/** 操作を行い、サーバーに送った内容を返す。応答の後、画面の更新が終わるまで待つ */
export async function generate(page, action = () => page.click("#generate-button")) {
    const [request] = await Promise.all([page.waitForRequest("**/api/graph"), action()]);
    await waitForGraph(page);
    return request.postDataJSON();
}

/** 折りたたまれている「詳しい設定」を開く */
export async function openOptions(page) {
    await page.click("#option-details > summary");
}

export async function openWithGraph(page, text = sampleText) {
    await page.goto("/");
    await page.fill("#query-text", text);
    return generate(page);
}

/** 検索結果の一覧の上位の文書名 */
export function topResults(page, count = 5) {
    return page.locator("#doc-panel-results .neighbor-item")
        .evaluateAll((items, n) => items.slice(0, n).map((item) => item.title), count);
}

/** サーバーの応答を書き換えてから画面に渡す */
export async function changeGraphResponse(page, change) {
    await page.route("**/api/graph", async (route) => {
        const response = await route.fetch();
        const body = await response.json();
        change(body);
        await route.fulfill({ response, json: body });
    });
}

export async function readDownload(page, action) {
    const [download] = await Promise.all([page.waitForEvent("download"), action()]);
    const chunks = [];
    for await (const chunk of await download.createReadStream()) chunks.push(chunk);
    return { name: download.suggestedFilename(), data: Buffer.concat(chunks) };
}
