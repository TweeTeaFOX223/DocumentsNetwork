// 通信ログに残さない、サーバーとの通信。検索結果の画面と地図の画面の両方で使う
import { connectionErrorMessage } from "./constants.js";
import { currentCollection } from "./store.js";

/* 検索対象の文書を番号(1始まり)で取得する関数。文書がなければnullを返す */
export async function fetchDocument(id, signal = undefined)
{
    const collection = currentCollection ? `?collection=${encodeURIComponent(currentCollection)}` : "";
    const response = await fetch(`./api/map/documents/${encodeURIComponent(id)}${collection}`, { signal });
    if (!response.ok) return null;
    const { id: documentId, name, text } = await response.json();
    return { name, text, documentId };
}

/* サーバーにJSONを送り、応答を返す関数。通信ログには残さない。失敗したときは、理由をエラーにする */
export async function postJson(path, payload, signal)
{
    let response;
    try {
        response = await fetch(path, {
            method: "POST",
            headers: { "Content-Type": "application/json" },
            body: JSON.stringify(payload),
            signal
        });
    } catch (error) {
        throw error?.name === "AbortError" ? error : new Error(connectionErrorMessage);
    }
    const body = await response.json().catch(() => null);
    if (!response.ok || !body) throw new Error(body?.error || `サーバーの応答を読み取れませんでした（HTTP ${response.status}）。`);
    return body;
}
