import { expect, generate, openOptions, readDownload, test, topResults, waitForGraph } from "./helpers.js";

const cars = "車は、内燃機関や電動モーターで動く自動車のことを指します。交通手段として広く利用され、日常生活やビジネスに欠かせないものとなっています。車にはセダン、SUV、トラック、スポーツカーなどさまざまな種類があり、用途や好みに応じて選ぶことができます。近年では、環境に配慮したハイブリッド車や電気自動車（EV）の普及が進んでいます。車のメンテナンスは安全運転のために重要で、定期的な点検やオイル交換、タイヤのチェックが必要です。";
const sweets = "スイーツは甘い食べ物やデザートのことを指します。ケーキ、クッキー、アイスクリーム、チョコレート、プリン、和菓子など、多種多様な種類があります。特に人気のスイーツには、チョコレートケーキやマカロン、タルトなどがあり、見た目も美しく味も楽しめるものが多いです。季節ごとの限定スイーツや、地域特有の名物スイーツもあり、旅行先での楽しみの一つとなっています。また、近年ではヘルシーなスイーツや、ヴィーガンスイーツなども注目されています。";

async function searchByTopic(page, text) {
    await page.goto("/");
    await openOptions(page);
    await page.check("#split-topics");
    await page.fill("#query-text", text);
    return generate(page);
}

test("話題ごとに検索し、結果を交互に並べて、話題で絞り込める", async ({ page, context }) => {
    expect(await searchByTopic(page, `${cars}\n${sweets}`)).toMatchObject({ splitTopics: true });
    await expect(page.locator("#generation-status")).toContainText("「話題ごとに検索（2個）」");
    await expect(page.locator("#option-summary")).toContainText("話題ごとに検索");
    // 文章は、話題の境目で分けて表示する
    await expect(page.locator("#template-query-document .topic-title")).toHaveText([/^話題1（.*車/, /^話題2（.*スイーツ/]);
    await expect(page.locator("#template-query-document .doc-text").last()).toHaveText(sweets);

    const badges = page.locator("#doc-panel-results .topic-badge");
    await expect(badges).toHaveCount(99);
    expect((await badges.allTextContents()).slice(0, 4)).toEqual(["話題1", "話題2", "話題1", "話題2"]);
    const order = await topResults(page, 6);

    // 絞り込むと、一覧と図の両方が、その話題の文書だけになる
    const filter = page.locator(".topic-filter button");
    await expect(filter).toHaveCount(3);
    await filter.nth(2).click();
    await expect(page.locator(".topic-filter button").nth(2)).toBeFocused();
    await expect(page.locator(".topic-filter button").nth(2)).toHaveAttribute("aria-pressed", "true");
    const count = await badges.count();
    await expect(page.locator("#doc-panel-results")).toContainText(`${count}件（話題2の文章との類似度順）`);
    expect(new Set(await badges.allTextContents())).toEqual(new Set(["話題2"]));
    await expect(page.locator("#box-network circle.is-active")).toHaveCount(count);
    expect(await topResults(page, 3)).toEqual([order[1], order[3], order[5]]);
    await page.locator("#doc-panel-results .neighbor-item").first().click();
    await expect(page.locator("#doc-panel-text .doc-rank")).toContainText("2位 ・ 話題2の文章との類似度");

    const { name, data } = await readDownload(page, () => page.click("#save-results-csv"));
    expect(name).toContain("話題ごとに検索");
    expect(data.toString().split("\r\n").slice(0, 3).map((line) => line.split(",")[1])).toEqual(["話題", "1", "2"]);

    // URLを開くと、同じ設定で作り直す
    const other = await context.newPage();
    await other.goto(page.url());
    await waitForGraph(other);
    await expect(other.locator("#split-topics")).toBeChecked();
    expect(await topResults(other, 6)).toEqual(order);
});

test("話題が1つなら、普通の検索と同じ結果になり、そのことを表示する", async ({ page }) => {
    await searchByTopic(page, cars);
    await expect(page.locator("#doc-panel-results")).toContainText("話題は1つと判定した");
    await expect(page.locator(".topic-filter, .topic-badge, .topic-title")).toHaveCount(0);
    const order = await topResults(page, 20);
    await page.uncheck("#split-topics");
    await expect(page.locator("#generation-stale")).toContainText("設定を変更しました");
    expect(await generate(page)).not.toHaveProperty("splitTopics");
    expect(await topResults(page, 20)).toEqual(order);
    await expect(page.locator("#doc-panel-results")).not.toContainText("話題は1つ");
});
