// 画面全体で使う名前と文言

export const connectionErrorMessage = "サーバーに接続できません。アプリが起動しているか確認してください。";
export const visualLabelMap = {
    SE: "スペクトラル法(SE)",
    MDS: "多次元尺度法(MDS)",
    CE: "クロスエントロピー法(CE)",
    KK: "ばねモデル法(KK)",
    KKCE: "ばねモデル＋CE混合(KKCE)",
    SGD: "ストレス最小化法(SGD)",
    TFDP: "t-FDP"
};
export const graphLabelMap = {
    MST: "最小全域木(MST)",
    KNN: "K最近傍法(KNN)",
    HML: "MST-hML法(HML)",
    MKNN: "相互K近傍＋MST(MKNN)"
};
// 論文にない配置方法
export const extraVisuals = ["KKCE", "SGD", "TFDP"];
// 線の目標の長さを決められる配置方法。「似ているほど線を短くする」は、これだけで使える
export const springVisuals = ["KK", "KKCE"];
export const rankingLabelMap = {
    TFIDF: "TF-IDF",
    BM25: "BM25",
    HYBRID: "BM25＋意味"
};
export const typedQueryName = "入力した文章";
export const boostedWeight = 3;
// ボックス id
export const boxFormId = "#box-form";
export const boxCategoryId = "#box-category";
export const boxNetworkId = "#box-network";
export const boxNetworkLayoutId = "#box-network-layout";
export const graphWorkspaceId = "#graph-workspace";
export const boxColorControlId = "#box-color-control";
export const boxDocumentDetailId = "#box-document-detail";
