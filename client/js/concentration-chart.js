// 類似貢献度の集まり方の折れ線グラフ
import { escapeQualityHtml } from "./quality-metrics.js";

const width = 900;
const height = 360;
const margin = { top: 16, right: 24, bottom: 48, left: 64 };
const plotWidth = width - margin.left - margin.right;
const plotHeight = height - margin.top - margin.bottom;
const textColor = "#435564";

/* 累積が、指定した割合に初めて達する語数を返す関数 */
export function getReach(values, level)
{
    return values.findIndex((value) => value >= level - 1e-9) + 1;
}

/* 語数の軸は対数にする。数語の違いと、数百語の違いを1枚で読み取れるようにするため */
function getScale(series)
{
    const maxRank = Math.max(10, ...series.map(({ values }) => values.length));
    return {
        maxRank,
        x: (rank) => margin.left + (Math.log10(rank) / Math.log10(maxRank)) * plotWidth,
        y: (value) => margin.top + (1 - value) * plotHeight,
        rank: (x) => Math.max(1, Math.min(maxRank, Math.round(maxRank ** ((x - margin.left) / plotWidth))))
    };
}

/** @param {{ name: string, color: string, values: number[] }[]} series */
export function renderConcentrationChart(series)
{
    const { maxRank, x, y } = getScale(series);
    const text = (px, py, anchor, content, extra = "") =>
        `<text x="${px}" y="${py}" text-anchor="${anchor}" font-size="12" fill="${textColor}" ${extra}>${escapeQualityHtml(content)}</text>`;
    const grid = [0, 0.25, 0.5, 0.75, 1].map((value) => `
        <line x1="${margin.left}" y1="${y(value)}" x2="${margin.left + plotWidth}" y2="${y(value)}" stroke="#e3e8ee"></line>
        ${text(margin.left - 10, y(value) + 4, "end", `${value * 100}%`)}
    `).join("");
    const ticks = [1, 10, 100, 1000, 10000, 100000].filter((rank) => rank <= maxRank).map((rank) => `
        <line x1="${x(rank)}" y1="${margin.top}" x2="${x(rank)}" y2="${margin.top + plotHeight}" stroke="#e3e8ee"></line>
        ${text(x(rank), height - 26, "middle", rank.toLocaleString("ja-JP"))}
    `).join("");
    const lines = series.map(({ color, values }) => {
        const points = values.map((value, i) => ({ rank: i + 1, value }))
            // 対数の軸では、語数の多い側の点が重なるため、見分けられない点を省く
            .filter(({ rank }, i) => i === 0 || i === values.length - 1 || Math.round(x(rank)) !== Math.round(x(rank - 1)))
            .map(({ rank, value }) => `${x(rank).toFixed(1)},${y(value).toFixed(1)}`);
        if (values.length < maxRank) points.push(`${x(maxRank)},${y(1)}`);
        return `<polyline points="${points.join(" ")}" fill="none" stroke="${color}" stroke-width="2" stroke-linejoin="round" stroke-linecap="round"></polyline>`;
    }).join("");
    // 半分に達するところに、手法の名前と語数を書く
    const halves = series.map(({ name, color, values }) => {
        const rank = getReach(values, 0.5);
        return `
            <circle cx="${x(rank)}" cy="${y(values[rank - 1])}" r="5" fill="${color}" stroke="#ffffff" stroke-width="2"></circle>
            ${text(x(rank) + 10, y(0.5) + 18, "start", `${name}：${rank.toLocaleString("ja-JP")}語`, `font-weight="700" stroke="#ffffff" stroke-width="4" paint-order="stroke"`)}
        `;
    }).join("");
    return `
        <div class="quality-legend">
            ${series.map(({ name, color }) => `<span><i class="is-line" style="background: ${color}"></i>${escapeQualityHtml(name)}</span>`).join("")}
        </div>
        <div class="concentration-plot">
            <svg viewBox="0 0 ${width} ${height}" role="img" aria-label="上位の単語が占める割合の折れ線グラフ。値は下の表にもあります">
                ${grid}
                ${ticks}
                <line x1="${margin.left}" y1="${y(0.5)}" x2="${margin.left + plotWidth}" y2="${y(0.5)}" stroke="${textColor}" stroke-width="1.5" stroke-dasharray="6 4"></line>
                ${lines}
                ${halves}
                <line class="concentration-cursor" y1="${margin.top}" y2="${margin.top + plotHeight}" stroke="${textColor}" visibility="hidden"></line>
                ${text(margin.left + plotWidth / 2, height - 6, "middle", "割合の大きい順に足した単語の数（対数の目盛り）")}
                ${text(16, margin.top + plotHeight / 2, "middle", "合計に占める割合", `transform="rotate(-90 16 ${margin.top + plotHeight / 2})"`)}
            </svg>
            <div class="concentration-tooltip" hidden></div>
        </div>
    `;
}

/* マウスの位置の語数と割合を表示する関数 */
export function bindConcentrationChart(container, series)
{
    const scale = getScale(series);
    const plot = container.querySelector(".concentration-plot");
    const svg = plot.querySelector("svg");
    const cursor = plot.querySelector(".concentration-cursor");
    const tooltip = plot.querySelector(".concentration-tooltip");
    plot.addEventListener("pointermove", (event) => {
        const frame = svg.getBoundingClientRect();
        const rank = scale.rank((event.clientX - frame.left) / frame.width * width);
        const x = scale.x(rank);
        cursor.setAttribute("x1", String(x));
        cursor.setAttribute("x2", String(x));
        cursor.setAttribute("visibility", "visible");
        tooltip.textContent = [
            `上位${rank.toLocaleString("ja-JP")}語`,
            ...series.map(({ name, values }) => `${name}：${((values[rank - 1] ?? 1) * 100).toFixed(1)}%`)
        ].join("\n");
        tooltip.hidden = false;
        const left = x / width * frame.width + 12;
        const isOver = left + tooltip.offsetWidth > frame.width;
        tooltip.style.left = `${isOver ? left - tooltip.offsetWidth - 24 : left}px`;
    });
    plot.addEventListener("pointerleave", () => {
        cursor.setAttribute("visibility", "hidden");
        tooltip.hidden = true;
    });
}
