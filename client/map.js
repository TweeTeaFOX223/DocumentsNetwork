// コーパス全体の地図(おまけの機能)。論文の研究の画面(index.html)とは独立している。
"use strict";

(() => {
    // 研究用の画面と同じ配色。文書数の多い7分類に色を付け、残りは灰色にまとめる
    const palette = ["#594beb", "#f8557e", "#04a3a7", "#9e7520", "#256127", "#b770f8", "#851e79"];
    const otherColor = "#c3ccd5";
    const temporaryColor = "#d9480f";
    const fadedColor = "rgba(160, 174, 190, 0.28)";
    const layoutNames = { TFDP: "t-FDP", SGD: "スパースストレス法", PMDS: "PivotMDS" };
    // 検索対象のコレクション(URLの?collection=)。nullなら起動時に読み込んだdefault
    const collection = new URLSearchParams(location.search).get("collection");
    const collectionQuery = collection ? `collection=${encodeURIComponent(collection)}` : "";
    if (collection) {
        document.querySelector("#back-to-search").href = `./?${collectionQuery}`;
        document.querySelector(".app-title").textContent = `コーパス全体の地図（おまけ）：${collection}`;
        document.title = `コーパス全体の地図：${collection}`;
    }

    const canvas = document.querySelector("#map-canvas");
    const context = canvas.getContext("2d");
    const loading = document.querySelector("#map-loading");
    const tooltip = document.querySelector("#map-tooltip");
    const searchStatus = document.querySelector("#search-status");

    const cache = new Map();
    let map = null;
    let view = { scale: 1, x: 0, y: 0 };
    let fitScale = 1;
    let selected = -1;
    let hovered = -1;
    let activeGroup = -1;
    // 色分けの種類。group は分類、topic は自動で分けた話題
    let colorMode = "group";
    // 話題の名前と、名前を置く地図上の位置。配置方法を変えるたびに求め直す
    let topicLabels = [];
    // 検索結果。文書の番号(0始まり) → { rank, similarity, keyword, contributions }
    let results = new Map();
    let queryPoint = null;
    let neighbors = [];
    let drawRequested = false;
    let requestCount = 0;

    function setStatus(message, isError = false) {
        searchStatus.textContent = message;
        searchStatus.classList.toggle("is-error", isError);
    }

    function groupColor(group) {
        return group < palette.length ? palette[group] : otherColor;
    }

    function currentGroups() {
        return colorMode === "topic"
            ? { groups: map.topics, names: map.topicNames }
            : { groups: map.groups, names: map.groupNames };
    }

    function colorOf(i) {
        const group = currentGroups().groups[i];
        if (activeGroup >= 0) {
            if (group !== activeGroup) return fadedColor;
            return group < palette.length ? palette[group] : temporaryColor;
        }
        if (results.size > 0 && !results.has(i)) return fadedColor;
        return groupColor(group);
    }

    function format(value, digits) {
        return value === null || value === undefined ? "—" : value.toFixed(digits);
    }

    // ---- データの読み込み ----

    async function loadLayout(layout) {
        if (cache.has(layout)) return cache.get(layout);
        const query = [`layout=${encodeURIComponent(layout)}`, collectionQuery].filter(Boolean).join("&");
        const response = await fetch(`./api/map?${query}`);
        const body = await response.json().catch(() => ({}));
        if (!response.ok) throw new Error(body.error || `地図を取得できませんでした（${response.status}）`);
        cache.set(layout, body);
        return body;
    }

    async function showLayout(layout) {
        const request = ++requestCount;
        loading.hidden = false;
        loading.textContent = cache.has(layout) ? "地図を表示しています…" : "地図を計算しています（初回は数秒かかります）…";
        try {
            const next = await loadLayout(layout);
            if (request !== requestCount) return;
            const first = map === null;
            map = next;
            buildNeighbors();
            placeTopicLabels();
            if (first) {
                // 分類がないデータでは、話題で色分けして始める
                if (map.groupNames.length < 2 && map.topicNames.length > 1) {
                    colorMode = "topic";
                    document.querySelector('input[name="color-mode"][value="topic"]').checked = true;
                }
                renderLegend();
            }
            fitView();
            if (results.size > 0) updateQueryPoint();
            renderMetrics(layout);
            canvas.setAttribute("aria-label", `コーパス全体の地図。${map.names.length}件の文書を${layoutNames[layout]}で配置しています`);
            loading.hidden = true;
            requestDraw();
        } catch (error) {
            if (request !== requestCount) return;
            loading.textContent = error.message;
        }
    }

    function buildNeighbors() {
        neighbors = map.names.map(() => []);
        for (let k = 0; k < map.edges.length; k += 2) {
            const a = map.edges[k], b = map.edges[k + 1];
            neighbors[a].push(b);
            neighbors[b].push(a);
        }
    }

    // 話題の名前を、その話題の文書の中央(xとyそれぞれの中央値)に置く
    function placeTopicLabels() {
        const members = map.topicNames.map(() => []);
        map.topics.forEach((topic, i) => members[topic].push(i));
        const median = (values) => values.sort((a, b) => a - b)[values.length >> 1];
        topicLabels = members
            .map((nodes, topic) => ({ topic, nodes, name: map.topicNames[topic] }))
            .filter(({ nodes, name }) => nodes.length > 0 && name !== "その他")
            .map(({ topic, nodes, name }) => ({
                topic, name, x: median(nodes.map(i => map.x[i])), y: median(nodes.map(i => map.y[i]))
            }));
    }

    // ---- 凡例と評価 ----

    function renderLegend() {
        const { groups, names } = currentGroups();
        const counts = names.map(() => 0);
        groups.forEach(g => counts[g]++);
        const legend = document.querySelector("#legend");
        legend.replaceChildren(...names.map((name, g) => {
            const item = document.createElement("li");
            const button = document.createElement("button");
            button.type = "button";
            button.dataset.group = String(g);
            button.setAttribute("aria-pressed", "false");
            const dot = document.createElement("span");
            dot.className = "legend-dot";
            dot.style.background = groupColor(g);
            const label = document.createElement("span");
            label.textContent = name;
            const count = document.createElement("span");
            count.className = "legend-count";
            count.textContent = `${counts[g]}件`;
            button.append(dot, label, count);
            button.addEventListener("click", () => toggleGroup(g));
            item.append(button);
            return item;
        }));
        const fromData = map.groupSource === "data";
        document.querySelector("#group-mode-label").textContent = fromData ? "データの分類" : "ファイル名から判定した分類";
        let note = "選ぶと、その文書だけを強調します。灰色のものも、選ぶと色が付きます。";
        if (names.length < 2) {
            if (colorMode === "topic") note = "文書が少ないか、話題が1つにまとまったため、色分けしていません。";
            else if (fromData) note = "データの分類が1種類だけのため、色分けしていません。";
            else note = "ファイル名が「名前-番号」の形式ではないため、分類していません。";
        }
        document.querySelector("#legend-note").textContent = note;
    }

    function setColorMode(mode) {
        colorMode = mode;
        activeGroup = -1;
        if (map) renderLegend();
        requestDraw();
    }

    function toggleGroup(group) {
        activeGroup = activeGroup === group ? -1 : group;
        document.querySelectorAll("#legend button").forEach(button => {
            const on = Number(button.dataset.group) === activeGroup;
            button.setAttribute("aria-pressed", String(on));
            button.querySelector(".legend-dot").style.background =
                on && activeGroup >= palette.length ? temporaryColor : groupColor(Number(button.dataset.group));
        });
        requestDraw();
    }

    function renderMetrics(current) {
        const body = document.querySelector("#metrics-body");
        body.replaceChildren(...Object.keys(layoutNames).map(layout => {
            const row = document.createElement("tr");
            row.classList.toggle("is-current", layout === current);
            const data = cache.get(layout);
            const cells = data
                ? [layoutNames[layout], `${format(data.seconds, 2)}秒`, format(data.metrics.stress, 3),
                    format(data.metrics.neighborhood, 3), `${format(data.metrics.overlap * 100, 0)}%`]
                : [layoutNames[layout], "—", "—", "—", "—"];
            row.replaceChildren(...cells.map(text => {
                const cell = document.createElement("td");
                cell.textContent = text;
                return cell;
            }));
            if (!data) row.title = "選ぶと計算します";
            return row;
        }));
        const graph = map.graph;
        document.querySelector("#graph-info").textContent =
            `グラフ：文書${map.names.length}件、線${graph.edges}本（互いに上位${graph.neighbors}件に選び合った組${graph.mutualEdges}本と、` +
            `全体をつなぐために加えた${graph.addedEdges}本）。作成に${format(graph.seconds, 2)}秒。`;
    }

    // ---- 表示範囲 ----

    function resizeCanvas() {
        const ratio = window.devicePixelRatio || 1;
        const rect = canvas.getBoundingClientRect();
        canvas.width = Math.max(1, Math.round(rect.width * ratio));
        canvas.height = Math.max(1, Math.round(rect.height * ratio));
        context.setTransform(ratio, 0, 0, ratio, 0, 0);
    }

    // 全体表示の倍率。描画領域ではなく、文書の点がある範囲を枠に合わせる
    function fitTransform() {
        const rect = canvas.getBoundingClientRect();
        let [x0, y0, x1, y1] = [Infinity, Infinity, -Infinity, -Infinity];
        for (let i = 0; i < map.x.length; i++) {
            x0 = Math.min(x0, map.x[i]);
            x1 = Math.max(x1, map.x[i]);
            y0 = Math.min(y0, map.y[i]);
            y1 = Math.max(y1, map.y[i]);
        }
        const margin = 12;
        const scale = Math.min((rect.width - 2 * margin) / Math.max(1, x1 - x0),
            (rect.height - 2 * margin) / Math.max(1, y1 - y0));
        return { scale, x: rect.width / 2 - (x0 + x1) / 2 * scale, y: rect.height / 2 - (y0 + y1) / 2 * scale };
    }

    function fitView() {
        if (!map) return;
        view = fitTransform();
        fitScale = view.scale;
        requestDraw();
    }

    function zoomAt(factor, cx, cy) {
        const scale = Math.min(fitScale * 60, Math.max(fitScale * 0.5, view.scale * factor));
        const actual = scale / view.scale;
        view = { scale, x: cx - (cx - view.x) * actual, y: cy - (cy - view.y) * actual };
        requestDraw();
    }

    function zoomCenter(factor) {
        const rect = canvas.getBoundingClientRect();
        zoomAt(factor, rect.width / 2, rect.height / 2);
    }

    function toScreen(i) {
        return [view.x + map.x[i] * view.scale, view.y + map.y[i] * view.scale];
    }

    function centerOn(i) {
        const rect = canvas.getBoundingClientRect();
        const scale = Math.max(view.scale, fitScale * 6);
        view = { scale, x: rect.width / 2 - map.x[i] * scale, y: rect.height / 2 - map.y[i] * scale };
        requestDraw();
    }

    function nodeRadius() {
        return Math.min(9, Math.max(2.5, map.radius * view.scale));
    }

    // 検索結果の文書は、ほかの文書に埋もれないように大きくする。件数が多いときは控えめにする
    function radiusOf(i) {
        const radius = nodeRadius();
        if (!results.has(i) || colorOf(i) === fadedColor) return radius;
        return results.size > 200 ? Math.max(4, radius) : Math.max(6, radius * 1.3);
    }

    // ---- 描画 ----

    function requestDraw() {
        if (drawRequested) return;
        drawRequested = true;
        requestAnimationFrame(() => {
            drawRequested = false;
            draw();
        });
    }

    function draw() {
        const rect = canvas.getBoundingClientRect();
        context.clearRect(0, 0, rect.width, rect.height);
        if (!map) return;
        document.querySelector("#view-zoom").textContent = `${Math.round(view.scale / fitScale * 100)}%`;
        const radius = nodeRadius();
        const n = map.names.length;
        const emphasis = activeGroup >= 0 || results.size > 0;

        if (document.querySelector("#toggle-edges").checked) {
            context.beginPath();
            for (let k = 0; k < map.edges.length; k += 2) {
                const [ax, ay] = toScreen(map.edges[k]);
                const [bx, by] = toScreen(map.edges[k + 1]);
                context.moveTo(ax, ay);
                context.lineTo(bx, by);
            }
            const opacity = results.size > 0 ? 0.025 : emphasis ? 0.05 : 0.1;
            context.strokeStyle = `rgba(70, 90, 110, ${opacity})`;
            context.lineWidth = 1;
            context.stroke();
        }

        // 強調しない文書を先に描き、強調する文書を上に重ねる。同じ色はまとめて塗る
        const layers = [new Map(), new Map()];
        const hits = [];
        for (let i = 0; i < n; i++) {
            const color = colorOf(i);
            if (results.has(i) && color !== fadedColor) {
                hits.push(i);
                continue;
            }
            const layer = layers[color === fadedColor ? 0 : 1];
            if (!layer.has(color)) layer.set(color, []);
            layer.get(color).push(i);
        }
        for (const layer of layers) {
            for (const [color, nodes] of layer) {
                context.beginPath();
                for (const i of nodes) {
                    const [x, y] = toScreen(i);
                    context.moveTo(x + radius, y);
                    context.arc(x, y, radius, 0, Math.PI * 2);
                }
                context.fillStyle = color;
                context.fill();
                if (layer === layers[1] && emphasis) {
                    context.strokeStyle = "rgba(255, 255, 255, 0.9)";
                    context.lineWidth = 1;
                    context.stroke();
                }
            }
        }

        if (document.querySelector("#toggle-topics").checked) drawTopicLabels();

        // 検索結果は、順位の高い文書ほど上に重ねる
        hits.sort((a, b) => results.get(b).rank - results.get(a).rank);
        for (const i of hits) {
            const [x, y] = toScreen(i);
            context.beginPath();
            context.arc(x, y, radiusOf(i), 0, Math.PI * 2);
            context.fillStyle = colorOf(i);
            context.fill();
            context.strokeStyle = "#1f2d3d";
            context.lineWidth = 1;
            context.stroke();
        }

        if (selected >= 0) {
            const [sx, sy] = toScreen(selected);
            context.beginPath();
            for (const j of neighbors[selected]) {
                const [x, y] = toScreen(j);
                context.moveTo(sx, sy);
                context.lineTo(x, y);
            }
            context.strokeStyle = "rgba(31, 45, 61, 0.75)";
            context.lineWidth = 1.5;
            context.stroke();
            ring(sx, sy, radiusOf(selected) + 4, "#1f2d3d", 2.5);
        }
        if (hovered >= 0 && hovered !== selected) {
            const [x, y] = toScreen(hovered);
            ring(x, y, radiusOf(hovered) + 3, "#1f2d3d", 1.5);
        }
        if (queryPoint) {
            const x = view.x + queryPoint[0] * view.scale;
            const y = view.y + queryPoint[1] * view.scale;
            context.beginPath();
            context.moveTo(x - 9, y);
            context.lineTo(x + 9, y);
            context.moveTo(x, y - 9);
            context.lineTo(x, y + 9);
            context.strokeStyle = "#ffffff";
            context.lineWidth = 6;
            context.stroke();
            context.strokeStyle = "#d62828";
            context.lineWidth = 3;
            context.stroke();
            context.font = "bold 13px sans-serif";
            context.lineWidth = 4;
            context.strokeStyle = "#ffffff";
            context.strokeText("クエリ（推定位置）", x + 12, y - 8);
            context.fillStyle = "#b42318";
            context.fillText("クエリ（推定位置）", x + 12, y - 8);
        }
    }

    // 話題の名前を、文書の多い話題から順に描く。重なる場合は上下にずらし、それでも重なれば省く
    function drawTopicLabels() {
        const height = 18;
        const placed = [];
        context.save();
        context.font = "bold 13px sans-serif";
        context.textAlign = "center";
        context.textBaseline = "middle";
        context.lineJoin = "round";
        // 検索中は、検索結果の点が読み取れるように薄くする
        context.globalAlpha = results.size > 0 ? 0.55 : 1;
        for (const { topic, name, x: mapX, y: mapY } of topicLabels) {
            if (colorMode === "topic" && activeGroup >= 0 && topic !== activeGroup) continue;
            const half = context.measureText(name).width / 2 + 4;
            const x = view.x + mapX * view.scale;
            const y = [0, -1, 1, -2, 2]
                .map(step => view.y + mapY * view.scale + step * height)
                .find(y => placed.every(p => Math.abs(p.x - x) >= p.half + half || Math.abs(p.y - y) >= height));
            if (y === undefined) continue;
            placed.push({ x, y, half });
            context.strokeStyle = "rgba(255, 255, 255, 0.92)";
            context.lineWidth = 5;
            context.strokeText(name, x, y);
            context.fillStyle = "#1f2d3d";
            context.fillText(name, x, y);
        }
        context.restore();
    }

    function ring(x, y, r, color, width) {
        context.beginPath();
        context.arc(x, y, r, 0, Math.PI * 2);
        context.strokeStyle = "#ffffff";
        context.lineWidth = width + 2;
        context.stroke();
        context.strokeStyle = color;
        context.lineWidth = width;
        context.stroke();
    }

    // ---- 操作 ----

    function nodeAt(px, py) {
        if (!map) return -1;
        let best = -1;
        let bestDistance = Infinity;
        // 強調している文書を優先して選ぶ
        for (const preferred of [true, false]) {
            for (let i = 0; i < map.names.length; i++) {
                if (preferred !== (colorOf(i) !== fadedColor)) continue;
                const [x, y] = toScreen(i);
                const d = (x - px) ** 2 + (y - py) ** 2;
                const limit = Math.max(radiusOf(i) + 3, 6);
                if (d <= limit * limit && d <= bestDistance) {
                    bestDistance = d;
                    best = i;
                }
            }
            if (best >= 0) return best;
        }
        return best;
    }

    function describe(i) {
        const { groups, names } = currentGroups();
        const parts = [map.names[i], names[groups[i]]];
        const hit = results.get(i);
        if (hit) parts.push(`${hit.rank}位`, `類似度 ${hit.similarity.toFixed(3)}`);
        return parts.join(" ・ ");
    }

    function showTooltip(i, px, py) {
        if (i < 0) {
            tooltip.hidden = true;
            return;
        }
        tooltip.textContent = describe(i);
        tooltip.hidden = false;
        const frame = canvas.getBoundingClientRect();
        const width = tooltip.offsetWidth;
        tooltip.style.left = `${Math.min(px + 14, frame.width - width - 4)}px`;
        tooltip.style.top = `${py + 16 > frame.height - 40 ? py - 40 : py + 16}px`;
    }

    async function select(i, { center = false } = {}) {
        selected = i;
        if (center && i >= 0) centerOn(i);
        requestDraw();
        document.querySelectorAll("#result-list button").forEach(button => {
            if (Number(button.dataset.index) === i) button.setAttribute("aria-current", "true");
            else button.removeAttribute("aria-current");
        });
        const detail = document.querySelector("#document-detail");
        if (i < 0) {
            detail.replaceChildren(paragraph("地図の点か、検索結果の一覧から文書を選んでください。", "empty"));
            return;
        }
        const name = paragraph(map.names[i], "doc-name");
        const hit = results.get(i);
        const meta = [
            ...(map.groupNames.length > 1 ? [`分類：${map.groupNames[map.groups[i]]}`] : []),
            `話題：${map.topicNames[map.topics[i]]}`,
            `つながる文書：${neighbors[i].length}件`
        ];
        if (hit) {
            meta.unshift(`${hit.rank}位・類似度 ${hit.similarity.toFixed(3)}`);
            // 類似度への寄与がほぼない単語(助詞など)は省く
            const words = hit.contributions.filter(c => c.share >= 0.005);
            meta.push(`似ている理由：${words.map(c => `${c.word}（${(c.share * 100).toFixed(1)}%）`).join("、")}`);
        }
        const text = paragraph("本文を読み込んでいます…", "doc-text");
        const link = document.createElement("a");
        link.href = `./${collection ? `?${collectionQuery}` : ""}#doc=${i + 1}`;
        link.textContent = "この文書に似た文書を、検索結果の画面で探す";
        const linkRow = paragraph("", "doc-meta");
        linkRow.append(link);
        detail.replaceChildren(name, paragraph(meta.join(" ／ "), "doc-meta"), linkRow, text);
        try {
            const response = await fetch(`./api/map/documents/${i + 1}${collection ? `?${collectionQuery}` : ""}`);
            const body = await response.json();
            if (selected !== i) return;
            text.textContent = response.ok ? body.text : body.error;
        } catch {
            if (selected === i) text.textContent = "本文を読み込めませんでした。";
        }
    }

    function paragraph(textContent, className) {
        const element = document.createElement("p");
        element.className = className;
        element.textContent = textContent;
        return element;
    }

    // ---- 検索 ----

    async function search() {
        const text = document.querySelector("#query-text").value.trim();
        if (!text) {
            setStatus("検索する文章を入力してください。", true);
            return;
        }
        if (!map) {
            setStatus("地図を表示していないため、検索できません。", true);
            return;
        }
        const limit = Number(document.querySelector("#search-limit").value);
        const button = document.querySelector("#search-button");
        button.disabled = true;
        setStatus("検索しています…");
        try {
            const response = await fetch("./api/v1/search", {
                method: "POST",
                headers: { "Content-Type": "application/json" },
                body: JSON.stringify(collection ? { text, limit, collection } : { text, limit })
            });
            const body = await response.json();
            if (!response.ok) throw new Error(body.detail || "検索できませんでした。");
            results = new Map(body.results.map(r => [r.id - 1, r]));
            // 凡例で選んだ分類や話題の強調が残っていると、検索結果が見えないため解除する
            if (activeGroup >= 0) toggleGroup(activeGroup);
            if (results.size === 0) {
                setStatus("共通する単語を持つ文書が見つかりませんでした。", true);
            } else {
                setStatus(`似ている文書${results.size}件を強調しています。赤い十字は、上位10件の位置を類似度で重み付けした平均で、クエリ文書の推定位置です。`);
            }
            updateQueryPoint();
            renderResults(body.results);
            requestDraw();
        } catch (error) {
            setStatus(error.message, true);
        } finally {
            button.disabled = false;
        }
    }

    function updateQueryPoint() {
        const top = [...results.entries()].sort((a, b) => a[1].rank - b[1].rank).slice(0, 10);
        const total = top.reduce((sum, [, hit]) => sum + hit.similarity, 0);
        queryPoint = total > 0
            ? [top.reduce((s, [i, h]) => s + map.x[i] * h.similarity, 0) / total,
                top.reduce((s, [i, h]) => s + map.y[i] * h.similarity, 0) / total]
            : null;
    }

    function renderResults(list) {
        const container = document.querySelector("#result-list");
        if (list.length === 0) {
            container.replaceChildren(paragraph("該当する文書はありません。", "empty"));
            return;
        }
        container.replaceChildren(...list.map(hit => {
            const item = document.createElement("li");
            const button = document.createElement("button");
            button.type = "button";
            button.dataset.index = String(hit.id - 1);
            const rank = document.createElement("span");
            rank.className = "rank";
            rank.textContent = `${hit.rank}位`;
            const name = document.createElement("span");
            name.className = "name";
            name.textContent = `${hit.name}（${hit.keyword}）`;
            const similarity = document.createElement("span");
            similarity.className = "similarity";
            similarity.textContent = hit.similarity.toFixed(3);
            button.append(rank, name, similarity);
            button.addEventListener("click", () => {
                select(hit.id - 1, { center: true });
                // 地図が画面の外にあるときは、地図が見えるところまで動かす
                const frame = canvas.getBoundingClientRect();
                if (frame.bottom < 120 || frame.top > window.innerHeight - 120) {
                    canvas.scrollIntoView({ block: "nearest" });
                }
            });
            item.append(button);
            return item;
        }));
    }

    function clearSearch() {
        results = new Map();
        queryPoint = null;
        setStatus("");
        document.querySelector("#result-list").replaceChildren(paragraph("文章で検索すると、似ている順に表示します。", "empty"));
        requestDraw();
    }

    // ---- イベント ----

    let drag = null;
    canvas.addEventListener("pointerdown", event => {
        canvas.setPointerCapture(event.pointerId);
        drag = { x: event.offsetX, y: event.offsetY, moved: false };
    });
    canvas.addEventListener("pointermove", event => {
        if (drag) {
            const dx = event.offsetX - drag.x, dy = event.offsetY - drag.y;
            if (drag.moved || Math.hypot(dx, dy) > 3) {
                drag.moved = true;
                canvas.classList.add("is-dragging");
                view = { ...view, x: view.x + dx, y: view.y + dy };
                drag.x = event.offsetX;
                drag.y = event.offsetY;
                tooltip.hidden = true;
                requestDraw();
            }
            return;
        }
        const i = nodeAt(event.offsetX, event.offsetY);
        if (i !== hovered) {
            hovered = i;
            requestDraw();
        }
        showTooltip(i, event.offsetX, event.offsetY);
    });
    canvas.addEventListener("pointerup", event => {
        if (drag && !drag.moved) select(nodeAt(event.offsetX, event.offsetY));
        drag = null;
        canvas.classList.remove("is-dragging");
    });
    canvas.addEventListener("pointerleave", () => {
        hovered = -1;
        tooltip.hidden = true;
        requestDraw();
    });
    canvas.addEventListener("wheel", event => {
        event.preventDefault();
        zoomAt(Math.exp(-event.deltaY * 0.0015), event.offsetX, event.offsetY);
    }, { passive: false });
    canvas.addEventListener("keydown", event => {
        const step = 60;
        const moves = { ArrowLeft: [step, 0], ArrowRight: [-step, 0], ArrowUp: [0, step], ArrowDown: [0, -step] };
        if (event.key === "+" || event.key === "=") zoomCenter(1.25);
        else if (event.key === "-") zoomCenter(0.8);
        else if (event.key === "0") fitView();
        else if (event.key === "Escape") select(-1);
        else if (moves[event.key]) {
            view = { ...view, x: view.x + moves[event.key][0], y: view.y + moves[event.key][1] };
            requestDraw();
        } else return;
        event.preventDefault();
    });

    document.querySelector("#zoom-in").addEventListener("click", () => zoomCenter(1.25));
    document.querySelector("#zoom-out").addEventListener("click", () => zoomCenter(0.8));
    document.querySelector("#reset-view").addEventListener("click", fitView);
    document.querySelector("#toggle-edges").addEventListener("change", requestDraw);
    document.querySelector("#toggle-topics").addEventListener("change", requestDraw);
    document.querySelectorAll('input[name="color-mode"]').forEach(input => {
        input.addEventListener("change", () => setColorMode(input.value));
    });
    document.querySelector("#search-button").addEventListener("click", search);
    document.querySelector("#clear-search").addEventListener("click", clearSearch);
    document.querySelector("#query-text").addEventListener("keydown", event => {
        if (event.key === "Enter" && (event.ctrlKey || event.metaKey)) search();
    });
    document.querySelectorAll('input[name="layout"]').forEach(input => {
        input.addEventListener("change", () => showLayout(input.value));
    });

    new ResizeObserver(() => {
        const before = canvas.getBoundingClientRect();
        resizeCanvas();
        if (map && before.width > 0) {
            const atFit = Math.abs(view.scale - fitScale) < 1e-9;
            fitScale = fitTransform().scale;
            if (atFit) fitView();
        }
        requestDraw();
    }).observe(canvas);

    resizeCanvas();
    showLayout(document.querySelector('input[name="layout"]:checked').value);
})();
