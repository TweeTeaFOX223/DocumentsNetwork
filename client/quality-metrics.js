const qualityVisualColorMap = {
    SE: "#d45555",
    MDS: "#2b7a78",
    CE: "#3b82a6",
    KK: "#8b5fbf"
};

function normalizeQualityVisualKey(visual)
{
    const text = String(visual || "").toUpperCase();
    if (text.includes("(SE)") || text.includes("SE")) return "SE";
    if (text.includes("(MDS)") || text.includes("MDS")) return "MDS";
    if (text.includes("(CE)") || text.includes("CE")) return "CE";
    if (text.includes("(KK)") || text.includes("KK")) return "KK";
    return String(visual || "?");
}

function escapeQualityHtml(text)
{
    return String(text || "")
        .replace(/&/g, "&amp;")
        .replace(/</g, "&lt;")
        .replace(/>/g, "&gt;")
        .replace(/"/g, "&quot;");
}

// withReference が false なら、論文の cv と on だけを計算する(蓄積したログの比較用)
function getVisualizationQualityMetrics(response, withReference = true)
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

// 論文の評価項目ではない参考指標(ストレス、近傍の保存率、エッジの交差数)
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
        stress,
        neighborhood: counted > 0 ? jaccard / counted : null,
        crossings
    };
}

function formatQualityValue(value, digits)
{
    return value === null || value === undefined || !Number.isFinite(value) ? "—" : value.toFixed(digits);
}

function getQualitySeriesFromLogs(requestLogs)
{
    return requestLogs
        .map((log, index) => {
            const metrics = getVisualizationQualityMetrics(log.response, false);
            if (!metrics) return null;
            const generation = log.generation || {};
            const visual = generation.visual || log.request?.networkType || "?";
            const visualKey = normalizeQualityVisualKey(visual);
            const label = [
                visual,
                generation.graph || log.request?.graphType || "?",
                generation.search || (log.request?.searchNum ? `${log.request.searchNum}件` : "?"),
                ...(log.request?.removeOverlaps ? ["重なり除去"] : []),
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
                visualKey,
                isLatest: index === requestLogs.length - 1
            };
        })
        .filter(Boolean);
}

function renderQualityScatter(points)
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
    const xMax = maxCv * 1.1;
    const yMax = Math.max(1, maxOverlap * 1.1);
    const xTicks = 4;
    const yTicks = 4;

    const xPos = (value) => margin.left + (value / xMax) * plotWidth;
    const yPos = (value) => margin.top + plotHeight - (value / yMax) * plotHeight;

    const xGrid = Array.from({ length: xTicks + 1 }, (_, i) => {
        const value = (xMax / xTicks) * i;
        const x = xPos(value);
        return `
            <line x1="${x}" y1="${margin.top}" x2="${x}" y2="${margin.top + plotHeight}" stroke="#e3e8ee" stroke-width="1"></line>
            <text x="${x}" y="${height - 18}" text-anchor="middle" font-size="11" fill="#667788">${value.toFixed(1)}</text>
        `;
    }).join("");
    const yGrid = Array.from({ length: yTicks + 1 }, (_, i) => {
        const value = (yMax / yTicks) * i;
        const y = yPos(value);
        return `
            <line x1="${margin.left}" y1="${y}" x2="${margin.left + plotWidth}" y2="${y}" stroke="#e3e8ee" stroke-width="1"></line>
            <text x="${margin.left - 16}" y="${y + 4}" text-anchor="end" font-size="11" fill="#667788">${value.toFixed(1)}</text>
        `;
    }).join("");
    const legendItems = Array.from(new Set(points.map((point) => point.visual)))
        .map((visual) => {
            const color = qualityVisualColorMap[normalizeQualityVisualKey(visual)] || "#667788";
            return `
                <div style="display:flex; align-items:center; gap:6px;">
                    <span style="display:inline-block; width:12px; height:12px; border-radius:50%; background:${color};"></span>
                    <span>${escapeQualityHtml(visual)}</span>
                </div>
            `;
        }).join("");

    const dots = points.map((point) => {
        const x = xPos(point.cv);
        const y = yPos(point.overlapPairs);
        const baseFill = qualityVisualColorMap[point.visualKey] || "#667788";
        const fill = baseFill;
        const radius = point.isLatest ? 6 : 4.5;
        const stroke = point.isLatest ? "#111111" : "#ffffff";
        const strokeWidth = point.isLatest ? 2 : 1.2;
        return `
            <g>
                <title>${escapeQualityHtml(`file=${point.fileName} | ${point.label} | cv=${point.cv.toFixed(2)} | on=${point.overlapPairs}`)}</title>
                <circle cx="${x}" cy="${y}" r="${radius}" fill="${fill}" fill-opacity="0.92" stroke="${stroke}" stroke-width="${strokeWidth}"></circle>
            </g>
        `;
    }).join("");

    return `
        <div class="quality-scatter-wrap">
            <div class="quality-scatter-title">蓄積されたグラフの比較散布図（左下ほど高評価）</div>
            <div style="display:flex; flex-wrap:wrap; align-items:center; gap:12px; margin:0 0 8px 0; font-size:12px; color:#445566;">
                <span style="font-weight:700;">凡例</span>
                ${legendItems}
                <div style="display:flex; align-items:center; gap:6px;">
                    <span style="display:inline-block; width:12px; height:12px; border-radius:50%; background:#ffffff; border:2px solid #111111;"></span>
                    <span>最新生成</span>
                </div>
            </div>
            <svg class="quality-scatter-svg" viewBox="0 0 ${width} ${height}" role="img" aria-label="visualization quality scatter plot">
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
