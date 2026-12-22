// 配置方法の色と形。色は、色覚の違いがあっても、どの2色の組み合わせも見分けられるように選んだ。
// 点が重なっても区別できるように、形も変える。形は、半径1の円とほぼ同じ面積の多角形で、KKは円にする
const visualMarks = {
    SE: { color: "#f8557e", shape: [[-0.89, -0.89], [0.89, -0.89], [0.89, 0.89], [-0.89, 0.89]] },
    MDS: { color: "#9e7520", shape: [[0, -1.4], [1.25, 0.85], [-1.25, 0.85]] },
    CE: { color: "#04a3a7", shape: [[0, -1.3], [1.3, 0], [0, 1.3], [-1.3, 0]] },
    KK: { color: "#594beb", shape: null },
    KKCE: { color: "#256127", shape: [[0, 1.4], [1.25, -0.85], [-1.25, -0.85]] }
};

/* 配置方法を表す点のSVGを作る関数 */
function renderVisualMark(visual, x, y, radius, attributes)
{
    const { color, shape } = visualMarks[normalizeQualityVisualKey(visual)] || { color: "#667788", shape: null };
    if (!shape) return `<circle cx="${x}" cy="${y}" r="${radius}" fill="${color}" ${attributes}></circle>`;
    const points = shape.map(([dx, dy]) => `${x + dx * radius},${y + dy * radius}`).join(" ");
    return `<polygon points="${points}" fill="${color}" ${attributes}></polygon>`;
}

/* 0から最大値までを、切りのよい間隔で5つ前後に分けた目盛りを返す関数 */
export function getTicks(max)
{
    const rough = max / 5;
    const power = 10 ** Math.floor(Math.log10(rough));
    const step = [1, 2, 2.5, 5, 10].map((n) => n * power).find((n) => n >= rough);
    return Array.from({ length: Math.ceil(max / step - 1e-9) + 1 }, (_, i) => Number((i * step).toPrecision(12)));
}

function normalizeQualityVisualKey(visual)
{
    const text = String(visual || "").toUpperCase();
    // ほかの名前を含むため、先に調べる
    if (text.includes("KKCE")) return "KKCE";
    if (text.includes("(SE)") || text.includes("SE")) return "SE";
    if (text.includes("(MDS)") || text.includes("MDS")) return "MDS";
    if (text.includes("(CE)") || text.includes("CE")) return "CE";
    if (text.includes("(KK)") || text.includes("KK")) return "KK";
    return String(visual || "?");
}

export function escapeQualityHtml(text)
{
    return String(text || "")
        .replace(/&/g, "&amp;")
        .replace(/</g, "&lt;")
        .replace(/>/g, "&gt;")
        .replace(/"/g, "&quot;");
}

// withReference が false なら、論文の cv と on だけを計算する(蓄積したログの比較用)
export function getVisualizationQualityMetrics(response, withReference = true)
{
    if (!response || !response.body || typeof response.body !== "object") return null;
    const body = response.body;
    if (!Array.isArray(body.edges) || !Array.isArray(body.nodes)) return null;

    const edgeLengths = body.edges.map((edge) => {
        const dx = Number(edge.x2) - Number(edge.x1);
        const dy = Number(edge.y2) - Number(edge.y1);
        return Math.sqrt(dx * dx + dy * dy);
    }).filter((value) => Number.isFinite(value));

    const edgeCount = edgeLengths.length;
    const meanEdgeLength = edgeCount > 0
        ? edgeLengths.reduce((sum, value) => sum + value, 0) / edgeCount
        : 0;
    const variance = edgeCount > 1
        ? edgeLengths.reduce((sum, value) => sum + Math.pow(value - meanEdgeLength, 2), 0) / edgeCount
        : 0;
    const stdDev = Math.sqrt(Math.max(0, variance));
    const cv = meanEdgeLength > 0 ? (stdDev / meanEdgeLength) * 100 : 0;

    let overlapPairs = 0;
    for (let i = 0; i < body.nodes.length; i++) {
        for (let j = i + 1; j < body.nodes.length; j++) {
            const left = body.nodes[i];
            const right = body.nodes[j];
            const dx = Number(left.cx) - Number(right.cx);
            const dy = Number(left.cy) - Number(right.cy);
            const distance = Math.sqrt(dx * dx + dy * dy);
            const radiusSum = Number(left.r || 0) + Number(right.r || 0);
            if (distance <= radiusSum) overlapPairs += 1;
        }
    }

    return {
        edgeCount,
        nodeCount: body.nodes.length,
        meanEdgeLength,
        stdDevEdgeLength: stdDev,
        cv,
        overlapPairs,
        ...(withReference ? getReferenceQualityMetrics(body.nodes, body.edges) : {})
    };
}

/* ほかのノードと重なり、相手の中心の方が近い部分の割合を、全ノードで平均する関数。
   ノードの円の中に格子状の点を取り、同じ距離の相手とは等分する */
function getHiddenShare(nodes)
{
    const GRID = 10;
    const circles = nodes.map((node) => ({ x: Number(node.cx), y: Number(node.cy), r: Number(node.r || 0) }));
    let hidden = 0;
    for (const circle of circles) {
        const others = circles.filter((other) => other !== circle
            && Math.hypot(circle.x - other.x, circle.y - other.y) < circle.r + other.r);
        if (others.length === 0) continue;
        let points = 0;
        let visible = 0;
        for (let i = -GRID; i <= GRID; i++) {
            for (let j = -GRID; j <= GRID; j++) {
                if (i * i + j * j > GRID * GRID) continue;
                points += 1;
                const dx = i / GRID * circle.r;
                const dy = j / GRID * circle.r;
                const own = Math.hypot(dx, dy);
                const rivals = others
                    .map((other) => ({ d: Math.hypot(circle.x + dx - other.x, circle.y + dy - other.y), r: other.r }))
                    .filter(({ d, r }) => d <= r && d < own + 1e-9);
                if (rivals.some(({ d }) => d <= own - 1e-9)) continue;
                visible += 1 / (rivals.length + 1);
            }
        }
        hidden += 1 - visible / points;
    }
    return nodes.length > 0 ? hidden / nodes.length : null;
}

// 論文の評価項目ではない参考指標(紛らわしい文書の数、隠れた割合、ストレス、近傍の保存率、エッジの交差数)
function getReferenceQualityMetrics(nodes, edges)
{
    const n = nodes.length;
    const indexById = new Map(nodes.map((node, i) => [Number(node.id), i]));
    const x = nodes.map((node) => Number(node.cx));
    const y = nodes.map((node) => Number(node.cy));
    const neighbors = nodes.map(() => new Set());
    const segments = [];
    for (const edge of edges) {
        const a = indexById.get(Number(edge.sourceId));
        const b = indexById.get(Number(edge.targetId));
        if (a === undefined || b === undefined || a === b || neighbors[a].has(b)) continue;
        neighbors[a].add(b);
        neighbors[b].add(a);
        segments.push([a, b]);
    }
    const distance = (i, j) => Math.hypot(x[i] - x[j], y[i] - y[j]);

    // ストレス: 全ノード対の (s × 配置上の距離 ÷ グラフ上の距離 − 1)² の平均。s は値が最小になる倍率
    let sumRatio = 0;
    let sumSquared = 0;
    let pairs = 0;
    for (let start = 0; start < n; start++) {
        const hops = new Array(n).fill(-1);
        hops[start] = 0;
        const queue = [start];
        for (let head = 0; head < queue.length; head++) {
            for (const next of neighbors[queue[head]]) {
                if (hops[next] < 0) {
                    hops[next] = hops[queue[head]] + 1;
                    queue.push(next);
                }
            }
        }
        for (let j = start + 1; j < n; j++) {
            if (hops[j] <= 0) continue;
            const ratio = distance(start, j) / hops[j];
            sumRatio += ratio;
            sumSquared += ratio * ratio;
            pairs += 1;
        }
    }
    const stress = pairs > 0 && sumSquared > 0
        ? Math.max(0, (pairs - sumRatio * sumRatio / sumSquared) / pairs)
        : null;

    // 近傍の保存率: 各ノードについて、エッジで結ばれたノードの集合と、配置上で近い同じ数のノードの集合の Jaccard 係数の平均
    let jaccard = 0;
    let counted = 0;
    for (let i = 0; i < n; i++) {
        const k = neighbors[i].size;
        if (k === 0) continue;
        const nearest = [...Array(n).keys()]
            .filter((j) => j !== i)
            .sort((a, b) => distance(i, a) - distance(i, b))
            .slice(0, k);
        const common = nearest.filter((j) => neighbors[i].has(j)).length;
        jaccard += common / (2 * k - common);
        counted += 1;
    }

    // 紛らわしい文書の数: エッジで結ばれた相手と同じかそれより近くにある、結ばれていないノードの数。全エッジの両方向の平均
    let intruders = 0;
    let directions = 0;
    for (let i = 0; i < n; i++) {
        const others = [...Array(n).keys()].filter((k) => k !== i && !neighbors[i].has(k)).map((k) => distance(i, k));
        for (const j of neighbors[i]) {
            const limit = distance(i, j);
            intruders += others.filter((d) => d <= limit).length;
            directions += 1;
        }
    }

    // エッジの交差数: 端点を共有しない2本のエッジが、端点以外で交わる組の数
    const side = (a, b, c) => Math.sign((x[b] - x[a]) * (y[c] - y[a]) - (y[b] - y[a]) * (x[c] - x[a]));
    let crossings = 0;
    for (let s = 0; s < segments.length; s++) {
        const [a, b] = segments[s];
        for (let t = s + 1; t < segments.length; t++) {
            const [c, d] = segments[t];
            if (a === c || a === d || b === c || b === d) continue;
            if (side(a, b, c) * side(a, b, d) < 0 && side(c, d, a) * side(c, d, b) < 0) crossings += 1;
        }
    }

    return {
        intruders: directions > 0 ? intruders / directions : null,
        hiddenShare: getHiddenShare(nodes),
        stress,
        neighborhood: counted > 0 ? jaccard / counted : null,
        crossings
    };
}

export function formatQualityValue(value, digits)
{
    return value === null || value === undefined || !Number.isFinite(value) ? "—" : value.toFixed(digits);
}

export function getQualitySeriesFromLogs(requestLogs)
{
    return requestLogs
        .map((log, index) => {
            const metrics = getVisualizationQualityMetrics(log.response, false);
            if (!metrics) return null;
            const generation = log.generation || {};
            const visual = generation.visual || log.request?.networkType || "?";
            const label = [
                visual,
                generation.graph || log.request?.graphType || "?",
                generation.search || (log.request?.searchNum ? `${log.request.searchNum}件` : "?"),
                ...(log.request?.removeOverlaps ? ["重なり除去"] : []),
                ...(log.request?.keepAspect ? ["縦横比維持"] : []),
                ...(log.request?.stableLayout ? ["形を安定"] : []),
                ...(log.request?.distinctKeywords ? ["色の偏り減"] : []),
                ...(log.request?.blendSimilarity ? ["通常の類似度も使用"] : []),
                ...(log.request?.ranking ? [log.request.ranking] : []),
                ...(log.request?.weights ? ["重み変更"] : [])
            ].join(" / ");
            return {
                index,
                cv: metrics.cv,
                overlapPairs: metrics.overlapPairs,
                label,
                fileName: generation.fileName || log.request?.name || "?",
                visual,
                isLatest: index === requestLogs.length - 1
            };
        })
        .filter(Boolean);
}

/* cvとonの散布図のHTMLを作る関数。isLatestの点は、縁を黒くして最も手前に描く */
export function renderQualityScatter(points, title = "蓄積されたグラフの比較散布図")
{
    if (!points.length) {
        return `<div class="quality-empty">評価対象のグラフがまだありません。</div>`;
    }

    const width = 900;
    const height = 340;
    const margin = { top: 18, right: 18, bottom: 52, left: 86 };
    const plotWidth = width - margin.left - margin.right;
    const plotHeight = height - margin.top - margin.bottom;
    const maxCv = Math.max(1, ...points.map((point) => point.cv));
    const maxOverlap = Math.max(1, ...points.map((point) => point.overlapPairs));
    const xTicks = getTicks(maxCv * 1.05);
    const yTicks = getTicks(maxOverlap * 1.05);
    const xMax = xTicks[xTicks.length - 1];
    const yMax = yTicks[yTicks.length - 1];

    const xPos = (value) => margin.left + (value / xMax) * plotWidth;
    const yPos = (value) => margin.top + plotHeight - (value / yMax) * plotHeight;

    const xGrid = xTicks.map((value) => {
        const x = xPos(value);
        return `
            <line x1="${x}" y1="${margin.top}" x2="${x}" y2="${margin.top + plotHeight}" stroke="#e3e8ee" stroke-width="1"></line>
            <text x="${x}" y="${height - 18}" text-anchor="middle" font-size="12" fill="#556576">${value}</text>
        `;
    }).join("");
    const yGrid = yTicks.map((value) => {
        const y = yPos(value);
        return `
            <line x1="${margin.left}" y1="${y}" x2="${margin.left + plotWidth}" y2="${y}" stroke="#e3e8ee" stroke-width="1"></line>
            <text x="${margin.left - 16}" y="${y + 4}" text-anchor="end" font-size="12" fill="#556576">${value}</text>
        `;
    }).join("");
    const legendItems = Array.from(new Set(points.map((point) => point.visual)))
        .map((visual) => `
            <span><svg viewBox="-8 -8 16 16" width="14" height="14" aria-hidden="true">${renderVisualMark(visual, 0, 0, 5.5, "")}</svg>${escapeQualityHtml(visual)}</span>
        `).join("");
    const hasLatest = points.some((point) => point.isLatest);

    const dots = points.map((point) => {
        const x = xPos(point.cv);
        const y = yPos(point.overlapPairs);
        const radius = point.isLatest ? 6 : 4.5;
        const stroke = point.isLatest ? "#111111" : "#ffffff";
        const strokeWidth = point.isLatest ? 2 : 1.2;
        return `
            <g>
                <title>${escapeQualityHtml(`${point.fileName}\n${point.label}\ncv ${point.cv.toFixed(2)}、on ${point.overlapPairs}`)}</title>
                ${renderVisualMark(point.visual, x, y, radius, `stroke="${stroke}" stroke-width="${strokeWidth}"`)}
            </g>
        `;
    }).join("");

    return `
        <div class="quality-scatter-wrap">
            <div class="quality-scatter-title">${escapeQualityHtml(title)}（左下ほど高評価）</div>
            <div class="quality-legend">
                <strong>凡例</strong>
                ${legendItems}
                ${hasLatest ? `<span><i class="is-latest"></i>最新生成</span>` : ""}
            </div>
            <svg class="quality-scatter-svg" viewBox="0 0 ${width} ${height}" role="img" aria-label="${escapeQualityHtml(title)}。横軸はcv、縦軸はon">
                ${xGrid}
                ${yGrid}
                <rect x="${margin.left}" y="${margin.top}" width="${plotWidth}" height="${plotHeight}" fill="transparent" stroke="#9cadbd" stroke-width="1.5"></rect>
                ${dots}
                <text x="${margin.left + plotWidth / 2}" y="${height - 4}" text-anchor="middle" font-size="12" fill="#425466">評価項目1: エッジ長の変動係数 cv</text>
                <text x="24" y="${margin.top + plotHeight / 2}" text-anchor="middle" font-size="12" fill="#425466" transform="rotate(-90 24 ${margin.top + plotHeight / 2})">評価項目2: 重なりペア数 on</text>
            </svg>
        </div>
    `;
}
