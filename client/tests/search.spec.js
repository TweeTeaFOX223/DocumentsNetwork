import { changeGraphResponse, expect, generate, openOptions, openWithGraph, sampleText, test, topResults, waitForGraph } from "./helpers.js";

const weightOf = (page, word) => page.locator("#word-weight-list li")
    .filter({ has: page.getByText(word, { exact: true }) }).locator("select");

test("文章からグラフを生成し、既定の条件だけを送る", async ({ page }) => {
    const request = await openWithGraph(page);
    expect(Object.keys(request).sort()).toEqual(
        ["graphType", "name", "networkType", "normalText", "removeOverlaps", "searchNum", "wakachiText"]);
    expect(request).toMatchObject({ networkType: "KK", graphType: "KNN", searchNum: "100", removeOverlaps: false });
    await expect(page.locator("#box-network circle")).toHaveCount(100);
    await expect(page.locator("#doc-panel-results .neighbor-item")).toHaveCount(99);
    await expect(page.locator("#box-category .legend-item").first()).toBeVisible();
    await expect(page.locator("#box-network .keyword-label").first()).toBeVisible();
    await expect(page.locator("#box-document-detail .keyword-highlight").first()).toBeVisible();
    expect(new URL(page.url()).hash).toContain("visual=KK&graph=KNN&num=100&text=");
});

test("文章が空なら生成せず、理由を表示する", async ({ page }) => {
    await page.goto("/");
    await page.click("#generate-button");
    await expect(page.locator("#generation-status")).toHaveText("文章を入力するか、ファイルを読み込んでください。");
    await expect(page.locator("#query-text")).toBeFocused();
});

test("配置方法などの設定を変えると、送る内容と表示に反映する", async ({ page }) => {
    await openWithGraph(page);
    await openOptions(page);
    await page.check('input[name="visual"][value="MDS"]');
    await page.check('input[name="graph"][value="MKNN"]');
    await page.check('input[name="num-k"][value="50"]');
    await page.check("#remove-overlaps");
    const request = await generate(page);
    expect(request).toMatchObject({ networkType: "MDS", graphType: "MKNN", searchNum: "50", removeOverlaps: true });
    await expect(page.locator("#box-network circle")).toHaveCount(50);
    await expect(page.locator("#generation-status")).toContainText("「重なり除去」");
    await expect(page.locator("#box-quality")).toContainText("配置後にノードの重なりを取り除いています");
});

test("論文外の配置方法と縦横比の設定を送り、URLから元に戻せる", async ({ page, context }) => {
    await openWithGraph(page);
    await openOptions(page);
    await page.check('input[name="visual"][value="KKCE"]');
    await page.check("#keep-aspect");
    expect(await generate(page)).toMatchObject({ networkType: "KKCE", keepAspect: true });
    await expect(page.locator("#generation-status")).toContainText("「ばねモデル＋CE混合(KKCE)」");
    await expect(page.locator("#generation-status")).toContainText("「縦横比を保つ」");
    await expect(page.locator("#box-quality")).toContainText("配置の縦横比を保って描いています");
    // 散布図では、名前の一部が同じCEやKKと区別する
    const colors = await page.locator("#box-quality .quality-legend svg > *").evaluateAll((items) => items.map((item) => item.getAttribute("fill")));
    expect(colors).toHaveLength(2);
    expect(new Set(colors).size).toBe(colors.length);

    const other = await context.newPage();
    await other.goto(page.url());
    await waitForGraph(other);
    await expect(other.locator('input[name="visual"][value="KKCE"]')).toBeChecked();
    await expect(other.locator("#keep-aspect")).toBeChecked();
    await other.close();

    await page.uncheck("#keep-aspect");
    expect(await generate(page)).not.toHaveProperty("keepAspect");
    await expect(page.locator("#box-quality")).not.toContainText("配置の縦横比を保って描いています");
});

test("図の形を安定させると、生成し直しても同じ図になり、URLから元に戻せる", async ({ page, context }) => {
    await openWithGraph(page);
    await openOptions(page);
    const positions = (target) => target.locator("#box-network circle").evaluateAll((circles) =>
        circles.map((circle) => `${circle.getAttribute("cx")},${circle.getAttribute("cy")}`));
    await page.check("#stable-layout");
    expect(await generate(page)).toMatchObject({ stableLayout: true });
    await expect(page.locator("#generation-status")).toContainText("「図の形を安定させる」");
    await expect(page.locator("#option-summary")).toContainText("図の形を安定させる");
    await expect(page.locator("#box-quality")).toContainText("図の形を安定させる処理を使っています");
    const first = await positions(page);
    await generate(page);
    expect(await positions(page)).toEqual(first);

    const other = await context.newPage();
    await other.goto(page.url());
    await waitForGraph(other);
    await expect(other.locator("#stable-layout")).toBeChecked();
    expect(await positions(other)).toEqual(first);
    await other.close();

    await page.uncheck("#stable-layout");
    expect(await generate(page)).not.toHaveProperty("stableLayout");
    await expect(page.locator("#box-quality")).not.toContainText("図の形を安定させる処理を使っています");
});

test("図の形を安定させると、条件を変えても、前の図の位置を引き継ぐ", async ({ page }) => {
    await openWithGraph(page);
    await openOptions(page);
    await page.check("#stable-layout");
    expect(await generate(page)).not.toHaveProperty("previous");
    const positions = () => page.locator("#box-network circle").evaluateAll((circles) =>
        Object.fromEntries(circles.map((c) => [c.dataset.nodeId, [Number(c.getAttribute("cx")), Number(c.dataset.baseCy)]])));
    const before = await positions();
    await page.check('input[name="num-k"][value="150"]');
    const request = await generate(page);
    expect(request.previous).toHaveLength(100);
    expect(request.previous[0]).toEqual({ document: 0, x: before[1][0], y: before[1][1] });
    const after = await positions();

    // 最初から計算した図より、同じ文書の移動が小さい
    const scratch = await page.evaluate(async (body) => {
        const response = await fetch("./api/graph", { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify(body) });
        return Object.fromEntries((await response.json()).nodes.map(({ id, cx, cy }) => [id, [cx, cy]]));
    }, { ...request, previous: [] });
    const moved = (points) => Object.keys(before).reduce((sum, id) =>
        sum + Math.hypot(points[id][0] - before[id][0], points[id][1] - before[id][1]), 0) / 100;
    expect(moved(after)).toBeLessThan(moved(scratch));

    // 同じ条件で生成し直すと、同じ図になる
    expect((await generate(page)).previous).toEqual(request.previous);
    expect(await positions()).toEqual(after);

    // 検索結果の文書を次のクエリ文書にすると、その文書の位置も引き継ぐ
    await page.locator("#doc-panel-results .neighbor-item").first().click();
    const next = await generate(page, () => page.getByRole("button", { name: "この文書に似た文書を探す" }).first().click());
    expect(next.previous.map(({ document }) => document)).toContain(next.excludeDocument);
});

test("通常の類似度も使うと、順位と説明語を変えずに線が変わり、URLから元に戻せる", async ({ page, context }) => {
    await openWithGraph(page);
    const edges = (target) => target.locator("#box-network line").evaluateAll((lines) => lines.length);
    const results = await topResults(page, 99);
    const before = await edges(page);
    await openOptions(page);
    await page.check("#blend-similarity");
    expect(await generate(page)).toMatchObject({ blendSimilarity: true });
    await expect(page.locator("#generation-status")).toContainText("「通常の類似度も使う」");
    await expect(page.locator("#option-summary")).toContainText("通常の類似度も使う");
    await expect(page.locator("#box-quality")).toContainText("通常の類似度も使って線を結んでいます");
    await expect(page.locator(".graph-note")).toContainText("2つの文書の内容が近い");
    expect(await topResults(page, 99)).toEqual(results);
    expect(await edges(page)).not.toBe(before);

    const other = await context.newPage();
    await other.goto(page.url());
    await waitForGraph(other);
    await expect(other.locator("#blend-similarity")).toBeChecked();
    await other.close();
});

test("似ているほど線を短くすると、類似度の高い線が短くなり、KKとKKCEだけで選べる", async ({ page, context }) => {
    await openWithGraph(page);
    await openOptions(page);
    const box = page.locator("#weighted-edges");
    const note = page.locator("#weighted-edges-note");
    // 類似度が上位と下位の4分の1の線について、長さの平均の比を返す
    const ratio = (request) => page.evaluate(async (body) => {
        const response = await fetch("./api/graph", { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify(body) });
        const { edges } = await response.json();
        edges.sort((a, b) => b.similarity - a.similarity);
        const count = Math.floor(edges.length / 4);
        const mean = (items) => items.reduce((sum, { x1, y1, x2, y2 }) => sum + Math.hypot(x1 - x2, y1 - y2), 0) / count;
        return mean(edges.slice(0, count)) / mean(edges.slice(-count));
    }, request);

    await expect(note).toBeHidden();
    await page.check('input[name="visual"][value="KKCE"]');
    await page.check("#keep-aspect");
    await page.check("#remove-overlaps");
    const plain = await ratio(await generate(page));
    await box.check();
    await expect(note).toContainText("おすすめ");
    const request = await generate(page);
    expect(request).toMatchObject({ networkType: "KKCE", weightedEdges: true });
    expect(await ratio(request)).toBeLessThan(plain * 0.8);
    await expect(page.locator("#generation-status")).toContainText("「似ているほど線を短くする」");
    await expect(page.locator("#option-summary")).toContainText("似ているほど線を短くする");
    await expect(page.locator("#box-quality")).toContainText("似ている文書を結ぶ線ほど短くしています");
    await expect(page.locator(".graph-note")).toContainText("線が濃く太い、または短いほど");

    const other = await context.newPage();
    await other.goto(page.url());
    await waitForGraph(other);
    await expect(other.locator("#weighted-edges")).toBeChecked();
    await other.close();

    // 使えない配置方法では送らず、戻すと選択も元に戻る
    await page.check('input[name="visual"][value="SE"]');
    await expect(box).toBeDisabled();
    await expect(note).toContainText("KKとKKCEだけで使えます");
    expect(await generate(page)).not.toHaveProperty("weightedEdges");
    await page.check('input[name="visual"][value="KK"]');
    await expect(box).toBeEnabled();
    await expect(box).toBeChecked();
});

test("色の偏りを減らすと、順位を変えずに、最も多い説明語の件数が減る", async ({ page, context }) => {
    await openWithGraph(page);
    const largest = (request) => page.evaluate(async (body) => {
        const response = await fetch("./api/graph", { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify(body) });
        const { nodes } = await response.json();
        const counts = new Map();
        nodes.slice(1).forEach(({ keyword }) => counts.set(keyword, (counts.get(keyword) || 0) + 1));
        return { ids: nodes.map(({ id }) => id), count: Math.max(...counts.values()) };
    }, request);
    const paper = await largest(await generate(page));
    await openOptions(page);
    await page.check("#distinct-keywords");
    const request = await generate(page);
    expect(request).toMatchObject({ distinctKeywords: true });
    await expect(page.locator("#generation-status")).toContainText("「色の偏りを減らす」");
    const distinct = await largest(request);
    expect(distinct.ids).toEqual(paper.ids);
    expect(distinct.count).toBeLessThan(paper.count);

    const other = await context.newPage();
    await other.goto(page.url());
    await waitForGraph(other);
    await expect(other.locator("#distinct-keywords")).toBeChecked();
    await other.close();
});

test("検索方法をBM25にすると順位が変わり、評価に注意書きを出す", async ({ page }) => {
    await openWithGraph(page);
    const before = await topResults(page);
    await openOptions(page);
    await page.selectOption("#ranking", "BM25");
    expect((await generate(page)).ranking).toBe("BM25");
    expect(await topResults(page)).not.toEqual(before);
    await expect(page.locator("#box-quality")).toContainText("論文外の検索条件（BM25）");
    // テストではモデルを指定していないため、意味検索は選べない
    await expect(page.locator('#ranking option[value="HYBRID"]')).toBeDisabled();
    await expect(page.locator("#ranking-note")).toContainText("--embedding");
});

test("単語の重みを変え、URLと「戻る」「進む」で同じ条件に戻せる", async ({ page, context }) => {
    await openWithGraph(page);
    await page.click("#word-weights summary");
    await weightOf(page, "バッテリー").selectOption("0");
    await weightOf(page, "カメラ").selectOption("3");
    await expect(page.locator("#word-weights-count")).toHaveText("（2語を変更）");
    const request = await generate(page, () => page.click("text=この重みで生成"));
    expect(request.weights).toEqual({ "バッテリー": 0, "カメラ": 3 });
    await expect(page.locator("#box-category")).not.toContainText("バッテリー");

    const other = await context.newPage();
    await other.goto(page.url());
    await waitForGraph(other);
    expect(await topResults(other)).toEqual(await topResults(page));
    await other.close();

    await generate(page, () => page.goBack());
    await expect(weightOf(page, "バッテリー")).toHaveValue("1");
    await generate(page, () => page.goForward());
    await expect(weightOf(page, "バッテリー")).toHaveValue("0");
    await page.click("#reset-word-weights");
    await expect(weightOf(page, "バッテリー")).toHaveValue("1");
    await expect(page.locator("#word-weights-count")).toBeEmpty();
});

test("似た文書をたどり、前の文書に戻れる", async ({ page, context }) => {
    await openWithGraph(page);
    const follow = async () => {
        await page.locator("#doc-panel-results .neighbor-item").first().click();
        return generate(page, () => page.click("text=この文書に似た文書を探す"));
    };
    const first = await follow();
    expect(first.excludeDocument).toBeGreaterThan(0);
    expect(await topResults(page, 99)).not.toContain(first.name.slice(2));
    await follow();
    const trail = page.locator("#query-trail button");
    await expect(trail).toHaveText(["入力した文章", first.name.slice(2)]);

    const results = await topResults(page);
    expect(page.url()).toMatch(/&doc=\d+$/);
    await generate(page, () => page.reload());
    await expect(trail).toHaveCount(2);
    const other = await context.newPage();
    await other.goto(page.url());
    await waitForGraph(other);
    expect(await topResults(other)).toEqual(results);
    await other.close();

    await generate(page, () => trail.first().click());
    await expect(page.locator("#query-text")).toHaveValue(sampleText);
    await expect(page.locator("#query-trail")).toBeHidden();
    await generate(page, () => page.goBack());
    await expect(trail).toHaveCount(2);

    // 文章を書き換えたら、たどった文書と単語の重みは消える
    await page.locator("#query-text").press("End");
    await page.locator("#query-text").pressSequentially("あ");
    await expect(page.locator("#query-trail")).toBeHidden();
    await expect(page.locator("#word-weights")).toBeHidden();
    expect(await generate(page)).not.toHaveProperty("excludeDocument");
});

test("URLの文書の番号がなければ、理由を表示する", async ({ page }) => {
    await page.goto("/#doc=99999");
    await expect(page.locator("#generation-status")).toHaveText("URLで指定された文書（99999番）が見つかりません。");
});

test("長い文章はURLに入れず、再読み込みでは元に戻す", async ({ page }) => {
    const text = sampleText.repeat(25);
    await openWithGraph(page, text);
    await expect(page.locator("#generation-status")).toContainText("URLに残したのは設定だけです");
    expect(page.url()).not.toContain("text=");
    await generate(page, () => page.reload());
    await expect(page.locator("#query-text")).toHaveValue(text);
});

test("サンプルとファイルを読み込める", async ({ page }) => {
    await page.goto("/");
    await page.click('[data-sample="クルマ"]');
    await expect(page.locator("#query-source")).toContainText("サンプル_クルマ");
    await page.setInputFiles("#query-file", { name: "question.txt", mimeType: "text/plain", buffer: Buffer.from("犬が\r\n公園で走る") });
    await expect(page.locator("#query-source")).toContainText("question.txt");
    // 編集していなければ、改行をそろえる前の文章を送る
    expect(await generate(page)).toMatchObject({ name: "1 question.txt", normalText: "犬が\r\n公園で走る" });
    await page.setInputFiles("#query-file", { name: "image.png", mimeType: "image/png", buffer: Buffer.from("x") });
    await expect(page.locator("#generation-status")).toHaveText("CSVファイルまたはテキストファイルを選択してください。");
});

test("サーバーのエラーと接続の失敗を表示し、前のグラフを消す", async ({ page }) => {
    await openWithGraph(page);
    await page.route("**/api/graph", (route) => route.fulfill({ status: 400, json: { error: "テスト用のエラー" } }));
    await page.click("#generate-button");
    await expect(page.locator("#generation-status")).toHaveText("グラフを生成できませんでした。テスト用のエラー");
    // 前のグラフの代わりに、グラフの欄にも理由を表示する
    await expect(page.locator("#box-network")).toHaveText("グラフを生成できませんでした。テスト用のエラー");
    await expect(page.locator("#box-network circle")).toHaveCount(0);
    await page.route("**/api/wakachi", (route) => route.abort());
    await page.click("#generate-button");
    await expect(page.locator("#generation-status")).toContainText("サーバーに接続できません");
    await expect(page.locator("#generate-button")).toBeEnabled();
});

test("文書の名前、本文、説明語に含まれるHTMLを実行しない", async ({ page }) => {
    const html = '<img src="x" onerror="window.injected = true">';
    await changeGraphResponse(page, (body) => {
        for (const node of body.nodes) {
            node.title = `${html} ${node.title}`;
            node.fileName = `${html}${node.fileName}`;
            node.keyword = html;
        }
        body.queryWords[0].word = html;
    });
    await openWithGraph(page, `${html} ${sampleText}`);
    await page.locator("#doc-panel-results .neighbor-item").first().click();
    await expect(page.locator("#doc-panel-text .doc-text")).toContainText("onerror");
    await page.click("#tab-log");
    await expect(page.locator('img[src="x"]')).toHaveCount(0);
    expect(await page.evaluate(() => "injected" in window)).toBe(false);
});

test("公開データの取得の状態を表示し、終わると検索対象に加える", async ({ page }) => {
    const base = { page: "https://example.com/", license: "CC BY 4.0", bytes: 21_000_000, message: null };
    const faq = { ...base, name: "faq", title: "官公庁のFAQ" };
    const failed = { ...base, name: "arguana", title: "議論文", state: "failed", received: 0, message: "<b>接続できません</b>。" };
    let ready = false;
    await page.route("**/api/samples", (route) => route.fulfill({
        json: [ready ? { ...faq, state: "ready", received: 21_000_000 } : { ...faq, state: "downloading", received: 10_500_000 }, failed]
    }));
    await page.route("**/api/v1/collections", async (route) => {
        const response = await route.fetch();
        const body = await response.json();
        if (ready) body.push({ name: "faq", documents: 22794, vocabulary: 1, readOnly: false, loaded: false, warnings: 0 });
        await route.fulfill({ response, json: body });
    });
    await page.goto("/");
    await page.click("#dataset-info summary");
    const list = page.locator("#sample-list");
    await expect(list).toContainText("官公庁のFAQ：取得中 50%（約21MB）");
    await expect(list).toContainText("登録できませんでした。<b>接続できません</b>。");
    await expect(page.locator("#collection-select option[value=faq]")).toHaveCount(0);
    ready = true;
    await expect(list).toContainText("登録済み（検索対象の「faq」）");
    await expect(page.locator("#collection-select option[value=faq]")).toHaveText("faq 22,794件");
});

test("英語のデータでは、例の文章も英語になる", async ({ page, request }) => {
    const name = "ui-test-english";
    const documents = Array.from({ length: 12 }, (_, i) => ({ name: `text${i}`, text: `Nuclear power plants generate electricity ${"and waste ".repeat(i)}` }));
    expect((await request.put(`/api/v1/collections/${name}`, { data: { documents } })).ok()).toBe(true);
    try {
        await page.goto(`/?collection=${name}`);
        await expect(page.locator("[data-sample]")).toHaveText(["Nuclear power", "Video games", "Education", "Vegetarian"]);
        await page.click('[data-sample="Nuclear power"]');
        await expect(page.locator("#query-source")).toContainText("サンプル_Nuclear power");
        await generate(page);
        await page.goto("/");
        await expect(page.locator("#dataset-summary")).toHaveText("データ 7,368件");
        await expect(page.locator("[data-sample]")).toHaveText(["ゆるキャラ", "クルマ", "スイーツ", "英語"]);
    } finally {
        await request.delete(`/api/v1/collections/${name}`);
    }
});

test("長文の公開データでは、内容に合う例を表示する", async ({ page, request }) => {
    const documents = Array.from({ length: 12 }, (_, i) => ({ name: `V01N01-${i}`, text: i % 2 ? `対訳コーパスを使って翻訳のモデルを学習する。${i}` : `画像を分類する。${"精度".repeat(i)}` }));
    expect((await request.put("/api/v1/collections/jnlp", { data: { documents } })).ok()).toBe(true);
    try {
        await page.goto("/?collection=jnlp");
        await expect(page.locator("[data-sample]")).toHaveText(["機械翻訳", "対話システム", "固有表現抽出", "自動要約"]);
        await page.click('[data-sample="機械翻訳"]');
        await expect(page.locator("#query-source")).toContainText("サンプル_機械翻訳");
        await generate(page);
    } finally {
        await request.delete("/api/v1/collections/jnlp");
    }
});

test("データを追加していなくても、検索対象の欄と追加の方法を表示する", async ({ page }) => {
    await page.goto("/");
    await page.click("#dataset-info summary");
    await expect(page.locator("#collection-select")).toBeVisible();
    await expect(page.locator("#sample-hint")).toContainText("--samples");
    await expect(page.locator("#sample-list")).toBeHidden();
});

test("登録したデータに検索対象を切り替えられる", async ({ page, request }) => {
    const name = "ui-test";
    const documents = Array.from({ length: 12 }, (_, i) => ({ name: `動物${i}.txt`, text: `犬と猫が公園で遊ぶ話 その${i} ${"走る".repeat(i)}` }));
    expect((await request.put(`/api/v1/collections/${name}`, { data: { documents } })).ok()).toBe(true);
    try {
        await page.goto("/");
        await page.click("#dataset-info summary");
        await expect(page.locator("#dataset-facts")).toContainText("7,368件");
        await page.selectOption("#collection-select", name);
        await expect(page.locator("#dataset-summary")).toHaveText(`データ ${name} 12件`);
        await page.fill("#query-text", "犬が公園で走る");
        expect((await generate(page)).collection).toBe(name);
        await expect(page.locator("#map-link")).toHaveAttribute("href", `./map.html?collection=${name}`);
    } finally {
        await request.delete(`/api/v1/collections/${name}`);
    }
});

test("生成ボタンは、設定を開かなくても画面に収まる", async ({ page }) => {
    await page.setViewportSize({ width: 1366, height: 650 });
    await page.goto("/");
    await expect(page.locator("#generate-button")).toBeInViewport({ ratio: 1 });
    await expect(page.locator('input[name="visual"][value="KK"]')).toBeHidden();
    await expect(page.locator("#option-summary")).toHaveText("KK・KNN・100件");
    await openOptions(page);
    await page.check('input[name="num-k"][value="50"]');
    await page.check("#keep-aspect");
    await expect(page.locator("#option-summary")).toHaveText("KK・KNN・50件・縦横比を保つ");
});

test("文章や設定を変えると、図に反映していないことを表示する", async ({ page }) => {
    const notice = page.locator("#generation-stale");
    await openWithGraph(page);
    await expect(notice).toBeHidden();
    await openOptions(page);
    await page.check('input[name="visual"][value="CE"]');
    await expect(notice).toHaveText("設定を変更しました。もう一度生成すると、図に反映されます。");
    await page.check('input[name="visual"][value="KK"]');
    await expect(notice).toBeHidden();
    await page.click("#word-weights summary");
    await weightOf(page, "カメラ").selectOption("3");
    await expect(notice).toContainText("設定を変更しました");
    await page.locator("#query-text").press("End");
    await page.locator("#query-text").pressSequentially("あ");
    await expect(notice).toContainText("文章を変更しました");
    await generate(page);
    await expect(notice).toBeHidden();
});

test("スマホの幅では、生成後にグラフまで動かす", async ({ page }) => {
    await page.setViewportSize({ width: 390, height: 844 });
    await openWithGraph(page);
    await expect(page.locator("#box-network")).toBeInViewport({ ratio: 0.5 });
    expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBe(390);
});
