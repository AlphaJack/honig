import { afterEach, beforeEach, expect, test } from "vite-plus/test";
import { page } from "vite-plus/test/browser";
import { createEditor, monaco } from "../web/editor.ts";

// Taller than any browser draws one element: 1.7M lines of 20 px are 34M px.
const LINES = 1_700_000;
const text = Array.from(
  { length: LINES },
  (_, i) =>
    `    description: line ${i + 1} of a description that runs past the right edge of the pane`,
).join("\n");

let parent: HTMLElement;
let editor: monaco.editor.IStandaloneCodeEditor;

beforeEach(() => {
  parent = Object.assign(document.createElement("div"), {
    style: "position: relative; width: 360px; height: 400px",
  });
  document.body.append(parent);
  editor = createEditor(parent, { value: text, language: "yaml" });
});

afterEach(() => {
  editor.getModel()?.dispose();
  editor.dispose();
  parent.remove();
});

const frame = () => new Promise((resolve) => requestAnimationFrame(resolve));
const visibleLines = () => editor.getVisibleRanges().map((r) => r.startLineNumber);

test("the last line of a file taller than the browser's largest element shows", async () => {
  editor.revealLine(LINES);
  await expect
    .poll(() => parent.querySelector(".view-lines")?.textContent)
    .toMatch(new RegExp(`line\\s${LINES}\\sof`));
});

test("the line numbers stay at the left edge, opaque, when the lines scroll sideways", async () => {
  editor.revealLine(LINES / 2);
  editor.setScrollLeft(300);
  await frame();
  const margin = parent.querySelector<HTMLElement>(".margin")!;
  expect(margin.getBoundingClientRect().left).toBe(parent.getBoundingClientRect().left);
  expect(getComputedStyle(margin).backgroundColor).not.toMatch(/transparent|rgba\(.*, 0\)/);
});

test("a click in the middle of the scrollbar track jumps to the middle of the file", async () => {
  await frame();
  const track = parent.querySelector<HTMLElement>(".scrollbar.vertical")!;
  // A track that shows only on hover lets a click through until the pointer has rested on it.
  expect(getComputedStyle(track).pointerEvents).not.toBe("none");
  const box = track.getBoundingClientRect();
  track.dataset.testid = "track";
  await page.getByTestId("track").click({ position: { x: box.width / 2, y: box.height / 2 } });
  await expect.poll(() => visibleLines()[0]).toBeGreaterThan(LINES * 0.45);
  expect(visibleLines()[0]).toBeLessThan(LINES * 0.55);
});
