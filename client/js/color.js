// 分類の色
import { store } from "./store.js";

// ノード数の多い分類から順に割り当てる色。白背景とのコントラストが3:1以上で、
// 色覚の違いがあっても、どの2色の組み合わせも見分けられるように選んだ。
// 8色以上では見分けにくくなるため、残りの分類は otherCategoryColor にまとめる。
export const categoryPalette = ["#594beb", "#f8557e", "#04a3a7", "#9e7520", "#256127", "#b770f8", "#851e79"];
export const otherCategoryColor = "#c3ccd5";
// 色を割り当てていない分類を凡例で選んだときだけ使う色
export const temporaryCategoryColor = "#d9480f";

export function toSaturatedColor(hexColor, saturationPercent)
{
    if (!hexColor || !hexColor.startsWith("#")) return hexColor;
    const clean = hexColor.replace("#", "");
    const full = clean.length === 3
        ? clean.split("").map((ch) => ch + ch).join("")
        : clean;
    if (full.length !== 6) return hexColor;

    const ratio = Math.max(0, Math.min(200, saturationPercent)) / 100;
    const r = parseInt(full.slice(0, 2), 16) / 255;
    const g = parseInt(full.slice(2, 4), 16) / 255;
    const b = parseInt(full.slice(4, 6), 16) / 255;
    const max = Math.max(r, g, b);
    const min = Math.min(r, g, b);
    const delta = max - min;
    const lightness = (max + min) / 2;
    let hue = 0;
    let saturation = 0;

    if (delta !== 0) {
        saturation = delta / (1 - Math.abs(2 * lightness - 1));
        if (max === r) hue = ((g - b) / delta) % 6;
        else if (max === g) hue = (b - r) / delta + 2;
        else hue = (r - g) / delta + 4;
        hue *= 60;
        if (hue < 0) hue += 360;
    }

    saturation = Math.min(1, saturation * ratio);

    const chroma = (1 - Math.abs(2 * lightness - 1)) * saturation;
    const x = chroma * (1 - Math.abs((hue / 60) % 2 - 1));
    const m = lightness - chroma / 2;

    let rr = 0, gg = 0, bb = 0;
    if (hue < 60) { rr = chroma; gg = x; bb = 0; }
    else if (hue < 120) { rr = x; gg = chroma; bb = 0; }
    else if (hue < 180) { rr = 0; gg = chroma; bb = x; }
    else if (hue < 240) { rr = 0; gg = x; bb = chroma; }
    else if (hue < 300) { rr = x; gg = 0; bb = chroma; }
    else { rr = chroma; gg = 0; bb = x; }

    const outR = Math.round((rr + m) * 255);
    const outG = Math.round((gg + m) * 255);
    const outB = Math.round((bb + m) * 255);
    return `#${outR.toString(16).padStart(2, "0")}${outG.toString(16).padStart(2, "0")}${outB.toString(16).padStart(2, "0")}`;
}

export function applyCategorySaturation()
{
    const targets = document.querySelectorAll("[data-base-color]");
    targets.forEach((el) => {
        const baseColor = el.getAttribute("data-base-color");
        const saturatedColor = toSaturatedColor(baseColor, store.categorySaturationPercent);
        if (el.tagName.toLowerCase() === "circle") {
            el.setAttribute("fill", saturatedColor);
        } else {
            el.style.setProperty("--category-color", saturatedColor);
        }
    });
}
