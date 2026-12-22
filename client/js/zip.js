// ZIPファイルの作成。1件ずつ圧縮してBlobに移すため、全体が数GBになっても、内容をメモリにためない

const crcTable = Uint32Array.from({ length: 256 }, (_, n) => {
    let c = n;
    for (let bit = 0; bit < 8; bit++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
    return c;
});

function getCrc32(bytes)
{
    let crc = 0xffffffff;
    for (let i = 0; i < bytes.length; i++) crc = crcTable[(crc ^ bytes[i]) & 0xff] ^ (crc >>> 8);
    return (crc ^ 0xffffffff) >>> 0;
}

/* [バイト数, 値]の並びを、リトルエンディアンのバイト列にする関数 */
function toBytes(fields)
{
    const view = new DataView(new ArrayBuffer(fields.reduce((sum, [size]) => sum + size, 0)));
    let offset = 0;
    for (const [size, value] of fields) {
        if (size === 2) view.setUint16(offset, value, true);
        else view.setUint32(offset, value, true);
        offset += size;
    }
    return view.buffer;
}

/* 日時を、ZIPの形式の時刻と日付にする関数 */
function toDosTime(date)
{
    return [
        date.getHours() << 11 | date.getMinutes() << 5 | date.getSeconds() >> 1,
        (date.getFullYear() - 1980) << 9 | (date.getMonth() + 1) << 5 | date.getDate()
    ];
}

/* ZIPを作る部品を返す関数。sizeは、これまでに加えた内容の圧縮後の大きさ */
export function createZip()
{
    /** @type {BlobPart[]} */
    const files = [];
    /** @type {BlobPart[]} */
    const directory = [];
    let size = 0;
    let directorySize = 0;
    let count = 0;
    return {
        get size() { return size; },

        /* 文字列を、1つのファイルとして加える関数 */
        async add(name, text)
        {
            const nameBytes = new TextEncoder().encode(name);
            const bytes = new TextEncoder().encode(text);
            const stream = new Blob([bytes]).stream().pipeThrough(new CompressionStream("deflate-raw"));
            const data = await new Response(stream).blob();
            const [time, date] = toDosTime(new Date());
            // 展開に必要な版(2.0)、名前がUTF-8であることの印、圧縮の方式(Deflate)、日時、CRC、大きさ、名前の長さ、追加の情報の長さ
            const common = [
                [2, 20], [2, 0x0800], [2, 8], [2, time], [2, date], [4, getCrc32(bytes)],
                [4, data.size], [4, bytes.length], [2, nameBytes.length], [2, 0]
            ];
            const header = toBytes([[4, 0x04034b50], ...common]);
            const entry = toBytes([[4, 0x02014b50], [2, 20], ...common, [2, 0], [2, 0], [2, 0], [4, 0], [4, size]]);
            files.push(new Blob([header, nameBytes, data]));
            directory.push(entry, nameBytes);
            size += header.byteLength + nameBytes.length + data.size;
            directorySize += entry.byteLength + nameBytes.length;
            count += 1;
        },

        toBlob()
        {
            const end = toBytes([[4, 0x06054b50], [2, 0], [2, 0], [2, count], [2, count], [4, directorySize], [4, size], [2, 0]]);
            return new Blob([...files, ...directory, end], { type: "application/zip" });
        }
    };
}
