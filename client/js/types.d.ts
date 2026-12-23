// 型検査(npm run check)だけで使う型。ブラウザには配信しない

// 選択子が文字列だと要素の種類が決まらないため、HTMLの要素として扱う。
// 入力欄などの種類が必要なときは、dom.js の find を使う
declare global {
    interface ParentNode {
        querySelector<E extends Element = HTMLElement>(selectors: string): E | null;
        querySelectorAll<E extends Element = HTMLElement>(selectors: string): NodeListOf<E>;
    }
}

/** 似ている理由になった単語と、類似度に占める割合 */
export interface Contribution { word: string; share: number }

/** /api/graph の応答のノード */
export interface GraphNode {
    id: number;
    category: number;
    keyword: string;
    rank: number;
    querySimilarity: number;
    contributions: Contribution[];
    /** この文書を見つけた話題の番号(1始まり)。話題ごとに検索したときだけある */
    topic?: number;
    fileName: string;
    title: string;
    cx: number;
    cy: number;
    r: number;
}

/** クエリ文書を分けた話題の1つ。text を順につなげると、元の文章に戻る */
export interface Topic { text: string; words: string[] }

/** /api/graph の応答のエッジ */
export interface GraphEdge {
    x1: number;
    y1: number;
    x2: number;
    y2: number;
    similarity: number;
    sourceId: number;
    targetId: number;
}

export interface GraphResponse {
    nodes: GraphNode[];
    edges: GraphEdge[];
    queryWords: Contribution[];
    /** 話題ごとに検索したときだけある */
    topics?: Topic[];
    seed: number;
}

/** 表示中のグラフの文書 */
export interface GraphDocument {
    id: number;
    name: string;
    keyword: string;
    color: string;
    isQuery: boolean;
    rank: number;
    querySimilarity: number;
    contributions: Contribution[];
    topic: number | null;
    plain: string;
    /** 本文の検索で比べるための、表記をそろえた本文 */
    searchable: string;
    /** 説明語に色を付けたHTML。本文はエスケープ済み */
    text: string;
}

/** documentId は検索対象の文書だけにあり、データ内の順番(1始まり)を表す */
export interface Query { name: string; text: string; documentId?: number }

export interface Category { keyword: string; total: number; color: string }

export interface NetworkOption {
    visual: string;
    graph: string;
    search: string;
    removeOverlaps: boolean;
    keepAspect: boolean;
    stableLayout: boolean;
    distinctKeywords: boolean;
    blendSimilarity: boolean;
    weightedEdges: boolean;
    splitTopics: boolean;
    ranking: string;
    weights: Record<string, number>;
    excludeDocument: number | null;
}

/** 前の図での文書の位置。document はデータ内の順番(1始まり)で、検索対象にないクエリ文書は0 */
export interface PreviousNode { document: number; x: number; y: number }

/** サーバーに送る内容 */
export interface GraphRequest {
    name: string;
    normalText: string;
    wakachiText?: string;
    networkType: string;
    graphType: string;
    searchNum: string;
    removeOverlaps: boolean;
    keepAspect?: boolean;
    stableLayout?: boolean;
    distinctKeywords?: boolean;
    blendSimilarity?: boolean;
    weightedEdges?: boolean;
    splitTopics?: boolean;
    previous?: PreviousNode[];
    collection?: string;
    ranking?: string;
    weights?: Record<string, number>;
    excludeDocument?: number;
}

/** /api/concentration の応答。累積は上位1語から順に並ぶ */
export interface ConcentrationResponse {
    documents: number;
    proposed: number[];
    baseline: number[];
    words: Contribution[];
}

/** /api/study(GET)の、同梱のグラフの説明 */
export interface StudySample {
    name: string;
    title: string;
    nodes: number;
    edges: number;
    published: { method: string; neighborhood: number; stress: number; intruders: number; crossings: number; overlapPairs: number; hiddenShare: number; cv: number }[];
}

/** /api/study(POST)の応答 */
export interface StudyReply {
    nodes: { id: number; label: string; cx: number; cy: number; r: number }[];
    edges: { x1: number; y1: number; x2: number; y2: number; sourceId: number; targetId: number }[];
    dropped: number;
    seconds: number;
}

/** /api/trialの応答。値は、クエリ、方法、指標の順に並ぶ */
export interface TrialReply {
    rows: string[];
    metrics: TrialMetric[];
    /** ほかの行と比べる基準にする行 */
    base: number | null;
    /** 最も良い方法の割合を数える、先頭からの行の数 */
    contest: number | null;
    values: (number | null)[][][];
    skipped: number;
    hasMore: boolean;
}

export interface TrialMetric {
    name: string;
    digits: number;
    isPercent: boolean;
    /** 良し悪しを決めない値はnull */
    isHigh: boolean | null;
    /** 正解の決め方。正解を使わない値はnull */
    judge: "auto" | "category" | null;
}

export interface LogRecord {
    timestamp: string;
    request: GraphRequest;
    response: { ok: boolean; status: number; statusText: string; contentType: string; body: any } | null;
    error: { message: string; at: string } | null;
    generation?: Record<string, any>;
}

export interface PanZoom {
    fit(): void;
    zoomBy(factor: number): void;
    reveal(nodeId: number): void;
}

/** 複数のモジュールで使う状態 */
export interface Store {
    documents: GraphDocument[];
    graphEdges: GraphEdge[];
    categories: Category[];
    topics: Topic[];
    shownTopic: number | null;
    nodeStacks: Map<number, number[]>;
    networkOption: NetworkOption | null;

    selectedNodeId: number | null;
    highlightedKeyword: string | null;
    searchText: string;

    categorySaturationPercent: number;
    isKeywordLabelVisible: boolean;
    isVerticallyStretched: boolean;
    graphDisplayMode: "side" | "full";
    isDocRatioChangedByUser: boolean;
    panZoom: PanZoom | null;
    viewCoordsState: { tx: number; ty: number; scale: number };
    selectDocTab: (name: "results" | "text" | "neighbors") => void;

    generatedQuery: Query | null;
    queryTrail: Query[];
    queryWords: Contribution[];
    wordWeights: Map<string, number>;
    queryFileLoading: Promise<void>;
    isGenerating: boolean;
    isRestoringConditions: boolean;
}

/** /api/taskの応答の1問。文書の番号は、クエリ文書を0とする、検索結果の順位 */
export interface TaskQuestion {
    nodes: {
        document: number;
        text: string;
        keyword: string;
        contributions: Contribution[];
        similar: number[];
        x: number;
        y: number;
        r: number;
    }[];
    edges: [number, number][];
    legend: string[];
    sample: number | null;
    choices: string[];
    answers: number[];
}

/** 「人による比較」の1問の記録 */
export interface UsabilityAnswer {
    condition: "list" | "colored" | "figure";
    /** 何番目に使った画面か(1始まり) */
    position: number;
    kind: "topic" | "reason";
    /** 課題ごとの問題の番号(1始まり) */
    number: number;
    /** クエリにした文書の、データ内の順番(1始まり) */
    query: number;
    chosen: string[];
    score: number;
    chance: number;
    seconds: number;
    state: "answered" | "skipped" | "timeout";
    opened: number;
    similarUsed: number;
}

export interface UsabilitySession {
    id: string;
    startedAt: string;
    isFinished: boolean;
    isTrial: boolean;
    participant: number | null;
    collection: string;
    seed: number;
    count: number;
    documents: number;
    answers: UsabilityAnswer[];
    ratings: { condition: "list" | "colored" | "figure"; ease: number; confidence: number }[];
    preference: string;
    comment: string;
}
