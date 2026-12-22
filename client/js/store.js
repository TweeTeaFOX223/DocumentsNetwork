// 複数のモジュールで使う状態

/** @type {import("./types.js").Store} */
export const store = {
    // 表示中のグラフ
    documents: [],
    graphEdges: [],
    categories: [],
    // クエリ文書を分けた話題と、一覧で絞り込んでいる話題の番号(1始まり)
    topics: [],
    shownTopic: null,
    // ノードの重なり。キーは文書のid、値は重なっている文書のidの配列
    nodeStacks: new Map(),
    // グラフを生成したときの条件
    networkOption: null,

    // 強調しているノード、説明語、検索欄の文字
    selectedNodeId: null,
    highlightedKeyword: null,
    searchText: "",

    // 表示設定。評価の計算と保存するSVGには影響しない
    categorySaturationPercent: 100,
    isKeywordLabelVisible: true,
    isVerticallyStretched: true,
    graphDisplayMode: "side",
    isDocRatioChangedByUser: false,
    panZoom: null,
    viewCoordsState: { tx: 0, ty: 0, scale: 1 },
    selectDocTab: () => {},

    // 最後に生成したグラフのクエリ文書と、その単語
    generatedQuery: null,
    // 「似た文書を探す」でたどってきたクエリ文書。古い順に並び、今のクエリ文書は含まない
    queryTrail: [],
    queryWords: [],
    // 「普通」から変えた単語の重みだけを持つ
    wordWeights: new Map(),
    queryFileLoading: Promise.resolve(),
    isGenerating: false,
    isRestoringConditions: false
};

/* 検索対象のコレクション(URLの?collection=)。nullなら起動時に読み込んだdefault */
export const currentCollection = new URLSearchParams(location.search).get("collection");
