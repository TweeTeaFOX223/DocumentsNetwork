// クエリ文書の入力、単語の重み、たどった文書
import { boostedWeight, boxFormId, typedQueryName } from "./constants.js";
import { createTextElement, find } from "./dom.js";
import { setGenerationStatus, updateFormState } from "./generation.js";
import { currentCollection, store } from "./store.js";

// ファイル、サンプル、検索対象の文書から読み込んだクエリ文書。{ name, text, documentId }
// documentId は検索対象の文書だけにあり、データ内の順番(1始まり)を表す
let loadedQuery = null;

export const maxTrailLength = 10;
// 入力欄の「例」のボタンで読み込む文章。日本語は 0_query のサンプルと同じ内容
const japaneseSamples = {
    "ゆるキャラ": "心を優しく癒すゆるキャラたち。ドアラ、ひこにゃん、せんとくんなどなど、そのクオリティの如何に関わらず、なぜか「大ブレイク」してしまうところもゆるキャラの魅力。",
    "クルマ": "車は、内燃機関や電動モーターで動く自動車のことを指します。交通手段として広く利用され、日常生活やビジネスに欠かせないものとなっています。車にはセダン、SUV、トラック、スポーツカーなどさまざまな種類があり、用途や好みに応じて選ぶことができます。近年では、環境に配慮したハイブリッド車や電気自動車（EV）の普及が進んでいます。車のメンテナンスは安全運転のために重要で、定期的な点検やオイル交換、タイヤのチェックが必要です。",
    "スイーツ": "スイーツは甘い食べ物やデザートのことを指します。ケーキ、クッキー、アイスクリーム、チョコレート、プリン、和菓子など、多種多様な種類があります。特に人気のスイーツには、チョコレートケーキやマカロン、タルトなどがあり、見た目も美しく味も楽しめるものが多いです。季節ごとの限定スイーツや、地域特有の名物スイーツもあり、旅行先での楽しみの一つとなっています。また、近年ではヘルシーなスイーツや、ヴィーガンスイーツなども注目されています。",
    "英語": "英語は世界中で最も広く使用されている言語の一つであり、ビジネス、科学、技術、エンターテイメントなど多くの分野で重要な役割を果たしています。英語を学ぶことで、異なる文化や考え方に触れ、グローバルなコミュニケーションが可能になります。また、英語の豊富な語彙と多様な表現力は、自己表現や情報伝達において大いに役立ちます。"
};
const englishSamples = {
    "Nuclear power": "Nuclear power plants generate large amounts of electricity without emitting carbon dioxide. However, radioactive waste stays dangerous for thousands of years, and accidents such as Chernobyl and Fukushima show that the risks can never be removed completely. Governments should invest in renewable energy such as wind and solar power instead.",
    "Video games": "Many parents worry that violent video games make children more aggressive. Critics want stricter age limits and a ban on the most violent games, while supporters argue that players can tell the difference between fantasy and real violence.",
    "Education": "University education is becoming more expensive every year. Some people believe that tuition should be free for all students, because society benefits from skilled graduates. Others argue that students should pay their own fees, since they will earn higher salaries in the future.",
    "Vegetarian": "Eating less meat is good for both our health and the environment. Raising animals for food uses a great deal of land and water, produces greenhouse gases, and causes animals to suffer. People can get enough protein from beans, nuts and vegetables."
};
// 自動で取得する長文のデータ(--samples)は、内容が偏っているため、合う文章を別に用意する
const collectionSamples = {
    jnlp: {
        "機械翻訳": "ニューラル機械翻訳では、大量の対訳コーパスを使ってモデルを学習する。しかし、対訳データが少ない言語や専門分野では、十分な翻訳精度が得られない。単言語コーパスの利用や、訳語の選択を改善する方法が研究されている。",
        "対話システム": "利用者と自然に会話できる対話システムを作るには、発話の意図を理解し、文脈に合った応答を生成する必要がある。雑談対話と、予約や案内などの課題を達成するための対話では、評価の方法も異なる。",
        "固有表現抽出": "文章から人名、地名、組織名などの固有表現を抽出する。形態素解析の結果や辞書を手がかりに、機械学習で単語ごとにラベルを付ける。正解データを作るには人手がかかる。",
        "自動要約": "新聞記事などの文書から重要な文を選び、短い要約を作る。文の位置や単語の重要度を使って文を選ぶ方法と、新しい文を生成する方法がある。人が作った要約と比べて評価する。"
    },
    crs: {
        "Arms sales": "Congress reviews proposed sales of weapons to foreign governments. The President must notify Congress before major arms sales, and lawmakers may try to block a sale because of human rights concerns or regional security.",
        "Health insurance": "Millions of Americans get health insurance through Medicare, Medicaid or private plans offered by employers. Congress has debated how to lower prescription drug prices and reduce surprise medical bills for patients.",
        "Immigration": "Asylum seekers and unaccompanied children arriving at the southwest border are processed by immigration officers. Policy options include border security funding, detention, and changes to asylum law.",
        "Climate change": "Greenhouse gas emissions from power plants and vehicles contribute to climate change. Policy options include a carbon tax, clean energy tax credits, and tighter emission standards."
    }
};

/* 入力欄の改行はLFにそろえられるため、比較のときだけ同じ形に直す関数 */
function normalizeNewlines(text)
{
    return text.replace(/\r\n?/g, "\n");
}

/* 入力されているクエリ文書を返す関数。読み込んだまま編集していなければ、元の文章をそのまま使う */
export function getQueryInput()
{
    const text = find("#query-text", HTMLTextAreaElement).value;
    if (loadedQuery && text === normalizeNewlines(loadedQuery.text)) return loadedQuery;
    return { name: typedQueryName, text };
}

function updateQuerySourceLabel()
{
    const query = getQueryInput();
    const label = document.querySelector("#query-source");
    label.textContent = query.text
        ? `${query.name}（${query.text.length}文字）`
        : "ファイルのドロップもできます";
    label.title = query.text ? query.name : "";
}

export function loadQuery(query, trail = [])
{
    loadedQuery = query;
    store.queryTrail = trail;
    find("#query-text", HTMLTextAreaElement).value = query.text;
    resetWordWeights();
    renderQueryTrail();
    updateQuerySourceLabel();
    setGenerationStatus("");
    updateFormState();
}

/* 入力欄の文章でグラフを生成する関数 */
export function submitQuery()
{
    find(boxFormId, HTMLFormElement).requestSubmit();
}

/* 文章を手で書き換えたときの処理 */
function handleQueryInput()
{
    updateQuerySourceLabel();
    if (store.wordWeights.size > 0 || store.queryWords.length > 0) resetWordWeights();
    if (store.queryTrail.length > 0) {
        store.queryTrail = [];
        renderQueryTrail();
    }
}

function loadQueryFile(file)
{
    if (!/\.(csv|txt)$/i.test(file.name)) {
        setGenerationStatus("CSVファイルまたはテキストファイルを選択してください。", true);
        return;
    }
    store.queryFileLoading = file.text()
        .then((text) => loadQuery({ name: file.name, text }))
        .catch(() => setGenerationStatus("ファイルを読み込めませんでした。", true));
}

/* たどってきたクエリ文書を表示する関数。押すと、その文書に戻る */
function renderQueryTrail()
{
    const nav = document.querySelector("#query-trail");
    nav.hidden = store.queryTrail.length === 0;
    nav.replaceChildren(createTextElement("span", "", "たどった文書:"), ...store.queryTrail.flatMap((query, index) => {
        const button = createTextElement("button", "sub-button", query.name);
        button.type = "button";
        button.title = `「${query.name}」に戻る`;
        button.addEventListener("click", () => {
            if (store.isGenerating) return;
            loadQuery(query, store.queryTrail.slice(0, index));
            submitQuery();
            document.querySelector("#query-text").focus({ preventScroll: true });
        });
        return [button, createTextElement("span", "", "›")];
    }), ...(store.queryTrail.length > 0 ? [createTextElement("span", "", "今の文書")] : []));
}

/* クエリ文書の単語と重みの選択肢を表示する関数 */
export function renderWordWeights()
{
    const list = document.querySelector("#word-weight-list");
    if (!list) return;
    list.replaceChildren(...store.queryWords.filter(({ share }) => share >= 0.0005).map(({ word, share }, index) => {
        const item = document.createElement("li");
        const label = createTextElement("label", "", word);
        label.htmlFor = `word-weight-${index}`;
        label.title = word;
        const select = document.createElement("select");
        select.id = label.htmlFor;
        [["0", "除く"], ["1", "普通"], [String(boostedWeight), "重視"]].forEach(([value, text]) => {
            select.add(new Option(text, value));
        });
        select.value = String(store.wordWeights.get(word) ?? 1);
        item.classList.toggle("is-excluded", select.value === "0");
        select.addEventListener("change", () => {
            if (select.value === "1") store.wordWeights.delete(word);
            else store.wordWeights.set(word, Number(select.value));
            item.classList.toggle("is-excluded", select.value === "0");
            updateWordWeightCount();
        });
        item.append(label, createTextElement("span", "word-weight-share", `${(share * 100).toFixed(1)}%`), select);
        return item;
    }));
    document.querySelector("#word-weights").hidden = list.childElementCount === 0;
    updateWordWeightCount();
}

function updateWordWeightCount()
{
    document.querySelector("#word-weights-count").textContent =
        store.wordWeights.size > 0 ? `（${store.wordWeights.size}語を変更）` : "";
}

/* 文章が変わったときに、前の文章の単語の重みを消す関数 */
function resetWordWeights()
{
    store.wordWeights.clear();
    store.queryWords = [];
    renderWordWeights();
}

/* 「例」のボタンを、検索対象のデータの内容と言語に合わせて並べる関数 */
export function renderSampleQueries(collection, isEnglish)
{
    const samples = Object.hasOwn(collectionSamples, collection) ? collectionSamples[collection]
        : isEnglish ? englishSamples : japaneseSamples;
    document.querySelector("#sample-queries").replaceChildren(createTextElement("span", "", "例:"),
        ...Object.entries(samples).map(([name, text]) => {
            const button = createTextElement("button", "sub-button", name);
            button.type = "button";
            button.dataset.sample = name;
            button.addEventListener("click", () => loadQuery({ name: `サンプル_${name}`, text }));
            return button;
        }));
}

export function setupQueryForm()
{
    renderSampleQueries("", false);
    const form = document.querySelector(boxFormId);
    const fileInput = find("#query-file", HTMLInputElement, form);

    form.querySelector("#query-text").addEventListener("input", handleQueryInput);
    // 文章、設定、単語の重みのどれを変えたときにも、それぞれの処理の後で呼ばれる
    form.addEventListener("input", updateFormState);
    form.addEventListener("change", updateFormState);
    form.querySelector("#open-in-map")?.addEventListener("click", () => {
        const { text, documentId } = getQueryInput();
        const hash = new URLSearchParams(documentId ? { doc: String(documentId) } : { text });
        const collection = currentCollection ? `?collection=${encodeURIComponent(currentCollection)}` : "";
        location.href = `./map.html${collection}#${hash}`;
    });
    form.querySelector("#reset-word-weights")?.addEventListener("click", () => {
        store.wordWeights.clear();
        renderWordWeights();
        updateFormState();
    });
    form.querySelector("#open-query-file").addEventListener("click", () => fileInput.click());
    fileInput.addEventListener("change", () => {
        if (fileInput.files.length > 0) loadQueryFile(fileInput.files[0]);
        fileInput.value = ""; // 同じファイルをもう一度選べるようにする
    });

    const hasFiles = (event) => event.dataTransfer?.types.includes("Files");
    form.addEventListener("dragover", (event) => {
        if (!hasFiles(event)) return;
        event.preventDefault();
        form.classList.add("is-dragover");
    });
    form.addEventListener("dragleave", (event) => {
        if (!form.contains(/** @type {Node | null} */ (event.relatedTarget))) form.classList.remove("is-dragover");
    });
    form.addEventListener("drop", (event) => {
        form.classList.remove("is-dragover");
        if (!hasFiles(event)) return;
        event.preventDefault();
        loadQueryFile(event.dataTransfer.files[0]);
    });
    updateQuerySourceLabel();
}
