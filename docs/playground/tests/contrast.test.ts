import { expect, test } from "vite-plus/test";
import "../web/style.css";
import { createEditor, monaco } from "../web/editor.ts";

// The contrast of two colours as WCAG computes it, from their `rgb()` values.
function contrast(a: string, b: string) {
  const luminance = (rgb: string) => {
    const [r, g, bl] = rgb
      .match(/[\d.]+/g)!
      .slice(0, 3)
      .map((n) => {
        const c = Number(n) / 255;
        return c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
      });
    return 0.2126 * r! + 0.7152 * g! + 0.0722 * bl!;
  };
  const [light, dark] = [luminance(a), luminance(b)].sort((x, y) => y - x);
  return (light! + 0.05) / (dark! + 0.05);
}

test("the selected item keeps a contrast of 4.5 on its tint", () => {
  const list = Object.assign(document.createElement("div"), { className: "list" });
  list.innerHTML = '<ul><li aria-selected="true"><em>struct</em>Order</li></ul>';
  document.body.append(list);
  const li = list.querySelector("li")!;
  const style = getComputedStyle(li);
  expect(contrast(style.color, style.backgroundColor)).toBeGreaterThanOrEqual(4.5);
  list.remove();
});

test("each token of a highlighted line keeps a contrast of 4.5 on the tint", async () => {
  const box = Object.assign(document.createElement("div"), {
    style: "width: 600px; height: 100px",
  });
  document.body.append(box);
  const editor = createEditor(box, {
    value: 'pub fn name() -> &str { "Order" } // The name',
    language: "rust",
  });
  editor.createDecorationsCollection([
    { range: new monaco.Range(1, 1, 1, 1), options: { isWholeLine: true, className: "found" } },
  ]);
  await new Promise((resolve) => setTimeout(resolve, 100));
  const tint = getComputedStyle(box.querySelector(".found")!).backgroundColor;
  const low = [...box.querySelectorAll<HTMLElement>(".view-line span span")]
    .filter((s) => s.textContent!.trim())
    .map((s) => [s.textContent, contrast(getComputedStyle(s).color, tint).toFixed(2)])
    .filter(([, ratio]) => Number(ratio) < 4.5);
  expect(low).toEqual([]);
  editor.dispose();
  box.remove();
});
