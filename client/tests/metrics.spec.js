import { expect, test } from "@playwright/test";
import { getReach } from "../js/concentration-chart.js";
import { getTicks, getVisualizationQualityMetrics } from "../js/quality-metrics.js";

const node = (id, cx, cy, r = 1) => ({ id, cx, cy, r });
const edge = (a, b) => ({ sourceId: a.id, targetId: b.id, x1: a.cx, y1: a.cy, x2: b.cx, y2: b.cy });
const measure = (nodes, edges) => getVisualizationQualityMetrics({ body: { nodes, edges } });

test("等間隔に並んだ直線では、cv、on、ストレス、交差が0になる", () => {
    const nodes = [node(1, 0, 0), node(2, 10, 0), node(3, 20, 0), node(4, 30, 0)];
    const metrics = measure(nodes, [edge(nodes[0], nodes[1]), edge(nodes[1], nodes[2]), edge(nodes[2], nodes[3])]);
    expect(metrics).toMatchObject({ edgeCount: 3, nodeCount: 4, meanEdgeLength: 10, cv: 0, overlapPairs: 0, crossings: 0 });
    expect(metrics.stress).toBeCloseTo(0, 10);
});

test("長さが異なるエッジと重なったノードから、cvとonを計算する", () => {
    // エッジの長さは2と6。平均4、標準偏差2なので、cvは50%
    const nodes = [node(1, 0, 0), node(2, 2, 0), node(3, 8, 0)];
    const metrics = measure(nodes, [edge(nodes[0], nodes[1]), edge(nodes[1], nodes[2])]);
    expect(metrics.cv).toBeCloseTo(50, 10);
    // 中心の距離が半径の和と等しい1と2も、重なりに数える
    expect(metrics.overlapPairs).toBe(1);
});

test("対角線の2本のエッジは、交差1と数える", () => {
    const nodes = [node(1, 0, 0), node(2, 10, 10), node(3, 10, 0), node(4, 0, 10)];
    expect(measure(nodes, [edge(nodes[0], nodes[1]), edge(nodes[2], nodes[3])]).crossings).toBe(1);
});

test("結ばれた相手より近くにある、結ばれていないノードを数える", () => {
    // 1と3を結ぶ。1から見ると2の方が近く、3から見ると2と4が同じか近い
    const nodes = [node(1, 0, 0), node(2, 4, 0), node(3, 10, 0), node(4, 20, 0)];
    expect(measure(nodes, [edge(nodes[0], nodes[2])]).intruders).toBeCloseTo((1 + 2) / 2, 10);
    // 同じ比率で拡大しても変わらない
    const large = nodes.map((n) => node(n.id, n.cx * 3, n.cy * 3));
    expect(measure(large, [edge(large[0], large[2])]).intruders).toBeCloseTo(1.5, 10);
    // 隣同士だけを結んだ直線では、紛らわしい文書はない
    expect(measure(nodes.slice(0, 2), [edge(nodes[0], nodes[1])]).intruders).toBe(0);
    expect(measure(nodes, []).intruders).toBeNull();
});

test("隠れた割合は、重なりの程度に応じて増える", () => {
    const share = (gap) => measure([node(1, 0, 0, 6), node(2, gap, 0, 6)], []).hiddenShare;
    expect(share(12)).toBe(0);
    // 完全に重なると、互いに半分ずつ見える
    expect(share(0)).toBeCloseTo(0.5, 10);
    expect(share(3)).toBeGreaterThan(share(6));
    expect(share(6)).toBeGreaterThan(share(11));
});

test("グラフを含まない応答では、評価を計算しない", () => {
    expect(getVisualizationQualityMetrics(null)).toBeNull();
    expect(getVisualizationQualityMetrics({ body: { error: "失敗" } })).toBeNull();
});

test("目盛りは、最大値を含む切りのよい値になる", () => {
    expect(getTicks(1)).toEqual([0, 0.2, 0.4, 0.6, 0.8, 1]);
    expect(getTicks(73)).toEqual([0, 20, 40, 60, 80]);
    expect(getTicks(0.7)).toEqual([0, 0.2, 0.4, 0.6, 0.8]);
    expect(getTicks(1234)).toEqual([0, 250, 500, 750, 1000, 1250]);
});

test("累積が指定した割合に初めて達する語数を返す", () => {
    expect(getReach([0.2, 0.5, 0.9, 1], 0.5)).toBe(2);
    expect(getReach([0.2, 0.49, 0.9, 1], 0.5)).toBe(3);
    expect(getReach([1], 0.8)).toBe(1);
});
