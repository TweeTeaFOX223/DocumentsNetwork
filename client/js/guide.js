// アプリのシーケンス図
import { loadLibrary } from "./dom.js";

let architectureMermaidRendered = false;

async function renderArchitectureMermaid()
{
    if (architectureMermaidRendered) return;
    const sequenceContainer = document.querySelector("#architecture-sequence-mermaid");
    architectureMermaidRendered = true;
    let mermaid;
    try {
        mermaid = await loadLibrary("./vendor/mermaid.min.js", "mermaid");
    } catch (error) {
        architectureMermaidRendered = false;
        sequenceContainer.textContent = error.message;
        return;
    }

    const sequenceDefinition = `
sequenceDiagram
    autonumber
    actor U as 利用者
    participant C as 画面(ブラウザ)
    box rgb(238, 243, 248) documents-network（1つのサーバー）
        participant M as 分かち書き<br/>/api/wakachi
        participant A as グラフ生成<br/>/api/graph
        participant D as 索引<br/>(メモリ上)
    end

    Note over M,D: 起動時
    D->>D: 0_data を読み込み、<br/>索引を作成

    Note over U,D: グラフの生成
    U->>C: クエリ文書を入力し、配置方法・グラフの種類・検索件数を選択
    C->>M: text(クエリ文書の原文)
    M-->>C: wakachiSentence(単語に分けた文章)
    C->>A: name / normalText / wakachiText / networkType / graphType / searchNum / removeOverlaps / keepAspect / ranking
    A->>D: 単語に分けたクエリ文書と検索件数
    D->>D: 類似文書を検索し、<br/>類似貢献度を計算
    D-->>A: 類似文書・類似度・類似貢献度
    A->>A: 構成グラフ(KNN / MST / HML / MKNN)を作成
    A->>A: 座標(SE / MDS / CE / KK / KKCE)を計算し、<br/>指定があれば重なりを取り除く
    A-->>C: nodes(座標・説明語・順位・類似度・貢献の大きい単語・本文)<br/>edges(つながりと類似度) / seed
    C->>C: ネットワーク図・凡例・検索結果の一覧を表示
    C->>C: cv と on(と論文外の参考指標)を計算し、<br/>評価と比較散布図を更新
    C-->>U: 可視化結果を表示

    Note over U,C: 生成後の操作(サーバーとは通信しない)
    U->>C: ノードや文書の選択、凡例の選択、本文の検索
    C-->>U: 該当する文書の強調、似ている理由・つながる文書・本文の表示
    `.trim();

    mermaid.initialize({
        startOnLoad: false,
        theme: "default",
        securityLevel: "loose",
        flowchart: {
            curve: "basis",
            htmlLabels: true
        }
    });
    sequenceContainer.textContent = sequenceDefinition;
    mermaid.run({ nodes: [sequenceContainer] });
}

export function bindArchitectureGuideModal()
{
    const openButton = document.querySelector("#open-architecture-guide");
    const closeButton = document.querySelector("#close-architecture-guide");
    const modal = document.querySelector("#architecture-modal");
    if (!openButton || !closeButton || !modal) return;

    const closeModal = () => {
        modal.classList.remove("is-visible");
        modal.setAttribute("aria-hidden", "true");
        openButton.focus();
    };
    const openModal = () => {
        modal.classList.add("is-visible");
        modal.setAttribute("aria-hidden", "false");
        closeButton.focus();
        renderArchitectureMermaid();
    };

    openButton.addEventListener("click", openModal);
    closeButton.addEventListener("click", closeModal);
    modal.addEventListener("click", (event) => {
        if (event.target === modal) closeModal();
    });
    document.addEventListener("keydown", (event) => {
        if (event.key === "Escape" && modal.classList.contains("is-visible")) {
            closeModal();
        }
    });
}
