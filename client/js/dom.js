// DOMの作成、ファイルの保存、ライブラリの読み込みなどの共通の処理

/**
 * 要素を1つ取得する関数。見つからないときと、種類が違うときはエラーにする
 * @template {Element} T
 * @param {string} selector
 * @param {new () => T} type
 * @param {ParentNode} [root]
 * @returns {T}
 */
export function find(selector, type, root = document)
{
    const element = root.querySelector(selector);
    if (!(element instanceof type)) throw new Error(`画面に ${selector} がありません。`);
    return element;
}

/** @type {Map<string, Promise<any>>} */
const libraries = new Map();

/* 大きなライブラリを、初めて使うときに読み込む関数。globalNameは、ライブラリがwindowに作る名前 */
export function loadLibrary(source, globalName)
{
    if (!libraries.has(source)) {
        libraries.set(source, new Promise((resolve, reject) => {
            const script = document.createElement("script");
            script.src = source;
            script.addEventListener("load", () => resolve(window[globalName]));
            script.addEventListener("error", () => {
                // 次に使うときに、もう一度読み込む
                libraries.delete(source);
                script.remove();
                reject(new Error("必要なファイルを読み込めませんでした。アプリが起動しているか確認してください。"));
            });
            document.head.appendChild(script);
        }));
    }
    return libraries.get(source);
}

/* ファイルの名前に使えない文字を置き換える関数 */
export function toSafeFileName(text)
{
    return String(text || "").replace(/[\\/:*?"<>|]/g, "_");
}

export function downloadFile(blob, name)
{
    const url = URL.createObjectURL(blob);
    const link = document.createElement("a");
    link.href = url;
    link.download = name;
    document.body.appendChild(link);
    link.click();
    link.remove();
    URL.revokeObjectURL(url);
}

export function getNowTokyoFileStamp()
{
    const now = new Date();
    const parts = new Intl.DateTimeFormat("sv-SE", {
        timeZone: "Asia/Tokyo",
        year: "numeric",
        month: "2-digit",
        day: "2-digit",
        hour: "2-digit",
        minute: "2-digit",
        second: "2-digit",
        hourCycle: "h23"
    }).formatToParts(now);
    const valueByType = {};
    parts.forEach((p) => {
        if (p.type !== "literal") valueByType[p.type] = p.value;
    });
    const ms = String(now.getMilliseconds()).padStart(3, "0");
    return `${valueByType.year}-${valueByType.month}-${valueByType.day}_${valueByType.hour}-${valueByType.minute}-${valueByType.second}-${ms}`;
}

export function createTextElement(tagName, className, text)
{
    const element = document.createElement(tagName);
    element.className = className;
    element.textContent = text;
    return element;
}

/* タブの切り替えを設定し、指定したタブを選ぶ関数を返す */
export function bindTabs(tabs)
{
    const select = (selected) => {
        tabs.forEach((tab) => {
            const isSelected = tab === selected;
            tab.setAttribute("aria-selected", String(isSelected));
            tab.tabIndex = isSelected ? 0 : -1;
            document.getElementById(tab.getAttribute("aria-controls")).hidden = !isSelected;
        });
    };
    tabs.forEach((tab, index) => {
        tab.addEventListener("click", () => select(tab));
        tab.addEventListener("keydown", (event) => {
            const step = { ArrowRight: 1, ArrowLeft: -1 }[event.key];
            if (!step) return;
            const next = tabs[(index + step + tabs.length) % tabs.length];
            select(next);
            next.focus();
        });
    });
    return select;
}

export async function copyTextToClipboard(text)
{
    try {
        if (navigator.clipboard && window.isSecureContext) {
            await navigator.clipboard.writeText(text);
            return true;
        }
        const temp = document.createElement("textarea");
        temp.value = text;
        temp.style.position = "fixed";
        temp.style.left = "-9999px";
        document.body.appendChild(temp);
        temp.focus();
        temp.select();
        const ok = document.execCommand("copy");
        document.body.removeChild(temp);
        return ok;
    } catch (_) {
        return false;
    }
}
