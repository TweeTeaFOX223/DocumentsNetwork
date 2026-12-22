// 評価指標の計算

/* 0から最大値までを、切りのよい間隔で5つ前後に分けた目盛りを返す関数 */
export function getTicks(max)
{
    const rough = max / 5;
    const power = 10 ** Math.floor(Math.log10(rough));
    const step = [1, 2, 2.5, 5, 10].map((n) => n * power).find((n) => n >= rough);
    return Array.from({ length: Math.ceil(max / step - 1e-9) + 1 }, (_, i) => Number((i * step).toPrecision(12)));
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
