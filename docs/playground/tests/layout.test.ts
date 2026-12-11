import { expect, test } from "vite-plus/test";
import { page } from "vite-plus/test/browser";
import "../web/style.css";
import { createEditor } from "../web/editor.ts";

test("an editor does not widen its pane before it lays out at the new width", async () => {
  const view = Object.assign(document.createElement("div"), {
    className: "view file",
    style: "width: 360px; height: 200px",
  });
  const box = Object.assign(document.createElement("div"), { className: "editor" });
  view.append(box);
  document.body.append(view);
  const editor = createEditor(box, { value: "openapi: 3.2.0" });
  await new Promise((resolve) => requestAnimationFrame(resolve));
  // The divider moves: the pane narrows in this frame, the editor lays out in the next one.
  view.style.width = "200px";
  expect(view.scrollWidth).toBe(view.clientWidth);
  editor.dispose();
  view.remove();
});

test("the stats keep a gap from the search when the header is narrow", async () => {
  await page.viewport(1000, 600);
  const header = document.createElement("header");
  header.innerHTML = `<div class="start"><h1>Honig Playground</h1></div>
    <div class="search"><input type="search" /></div>
    <div id="stats">426 297 lines, 2 341 warnings in 12.3 s</div>`;
  document.body.append(header);
  const search = header.querySelector(".search input")!.getBoundingClientRect();
  const stats = header.querySelector("#stats")!;
  const range = document.createRange();
  range.selectNodeContents(stats);
  expect(Math.round(range.getBoundingClientRect().left - search.right)).toBeGreaterThanOrEqual(12);
  header.remove();
});
