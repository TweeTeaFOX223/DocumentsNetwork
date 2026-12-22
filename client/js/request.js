// サーバーへの送信
import { connectionErrorMessage } from "./constants.js";
import { generateComponents } from "./graph.js";
import { createLogRecord, updateLogError, updateLogResponse } from "./log.js";
import { currentCollection, store } from "./store.js";

const maxBytes = {
    requestBody: 5000000,
    name: 4095,
    normalText: 262143,
    wakachiToken: 511
};

function getUtf8ByteLength(text)
{
    return new TextEncoder().encode(text).length;
}

function getMaxWakachiTokenBytes(wakachiText)
{
    const tokens = wakachiText.split(/\s+/).filter(Boolean);
    let maxTokenBytes = 0;
    for (const token of tokens) {
        const tokenBytes = getUtf8ByteLength(token);
        if (tokenBytes > maxTokenBytes) maxTokenBytes = tokenBytes;
    }
    return maxTokenBytes;
}

export function validateUploadDocument(uploadDocument, requestPayload)
{
    const errors = [];
    const nameBytes = getUtf8ByteLength(uploadDocument.name);
    const normalTextBytes = getUtf8ByteLength(uploadDocument.normalText);
    const maxWakachiTokenBytes = getMaxWakachiTokenBytes(uploadDocument.wakachiText);
    const requestBytes = getUtf8ByteLength(JSON.stringify(requestPayload));

    if (nameBytes > maxBytes.name) {
        errors.push(`name が上限を超えています (${nameBytes} bytes / 上限 ${maxBytes.name} bytes)`);
    }
    if (normalTextBytes > maxBytes.normalText) {
        errors.push(`normalText が上限を超えています (${normalTextBytes} bytes / 上限 ${maxBytes.normalText} bytes)`);
    }
    if (maxWakachiTokenBytes > maxBytes.wakachiToken) {
        errors.push(`wakachiText 内の1トークンが上限を超えています (最大 ${maxWakachiTokenBytes} bytes / 上限 ${maxBytes.wakachiToken} bytes)`);
    }
    if (requestBytes > maxBytes.requestBody) {
        errors.push(`リクエスト全体が大きすぎます (${requestBytes} bytes / 推奨上限 ${maxBytes.requestBody} bytes)`);
    }

    return {
        valid: errors.length === 0,
        errors: errors
    };
}

/* サーバーに送る内容を作る関数。論文の方法から変えていない条件は送らない。
   previousは前の図での文書の位置で、「図の形を安定させる」ときだけ使う */
export function createRequestPayload(uploadDocument, option, previous = [])
{
    const payload = {
        name: uploadDocument.name,
        normalText: uploadDocument.normalText,
        wakachiText: uploadDocument.wakachiText,
        networkType: option.visual,
        graphType: option.graph,
        searchNum: option.search,
        removeOverlaps: option.removeOverlaps === true
    };
    // 起動時に読み込んだデータ(default)以外を検索するときだけ送る
    if (currentCollection) payload.collection = currentCollection;
    if (option.keepAspect) payload.keepAspect = true;
    if (option.stableLayout) payload.stableLayout = true;
    if (option.stableLayout && previous.length > 0) payload.previous = previous;
    if (option.distinctKeywords) payload.distinctKeywords = true;
    if (option.blendSimilarity) payload.blendSimilarity = true;
    if (option.weightedEdges) payload.weightedEdges = true;
    if (option.splitTopics) payload.splitTopics = true;
    if (option.ranking !== "TFIDF") payload.ranking = option.ranking;
    if (Object.keys(option.weights).length > 0) payload.weights = option.weights;
    if (option.excludeDocument) payload.excludeDocument = option.excludeDocument;
    return payload;
}

/* 分かち書きした文章を取得する関数 */
export async function getWakachiSentence(sentence)
{
    const response = await fetch("./api/wakachi", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ text: sentence })
    }).catch(() => {
        throw new Error(connectionErrorMessage);
    });
    if (!response.ok) throw new Error(`分かち書きに失敗しました (HTTP ${response.status})`);
    return (await response.json()).wakachiSentence;
}

/* ネットワーク図の生成関数。isDrawnがfalseなら図を描かず、isKeptがfalseなら通信ログに残さない */
export async function generateNetWork(uploadDocument, optionOverride = null, previous = [], { isDrawn = true, isKept = true } = {})
{
    const option = optionOverride || store.networkOption;
    const requestPayload = createRequestPayload(uploadDocument, option, previous);
    const logRecord = createLogRecord(requestPayload, isKept);
    let responseReceived = false;

    // バックエンド側からデータを取得
    try {
        const response = await fetch("./api/graph", {
            method: "POST",
            headers: {
                "Content-Type": "application/json"
            },
            body: JSON.stringify(requestPayload),
        });

        const responseText = await response.text();
        responseReceived = true;
        let responseJson = null;
        try {
            responseJson = responseText ? JSON.parse(responseText) : null;
        } catch (jsonError) {
            responseJson = null;
        }

        updateLogResponse(logRecord, response, responseText, responseJson);

        if (!response.ok) {
            const detail = responseJson?.error || response.statusText;
            updateLogError(logRecord, `HTTP ${response.status} ${detail}`);
            return { success: false, logRecord, message: detail };
        }

        if (!responseJson) {
            updateLogError(logRecord, "JSON parse failed: response is not valid JSON.");
            return { success: false, logRecord, message: "サーバーの応答を読み取れませんでした。" };
        }

        if (isDrawn) generateComponents(responseJson); // DOM を生成
        return { success: true, logRecord, responseJson };
    }
    catch (error) {
        updateLogError(logRecord, String(error));
        console.error('Fetch error:', error);
        const message = responseReceived
            ? "結果の表示中にエラーが発生しました。"
            : connectionErrorMessage;
        return { success: false, logRecord, message };
    }
}
