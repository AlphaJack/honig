import { expect, test } from "vite-plus/test";
import { page } from "vite-plus/test/browser";
import "../web/style.css";
import markup from "../index.html?raw";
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

test("the code starts at the height of the description", async () => {
  await page.viewport(1200, 700);
  const body = new DOMParser().parseFromString(markup, "text/html").body;
  const main = document.importNode(body.querySelector("main")!, true);
  main.style.height = "600px";
  document.body.append(main);
  const top = (id: string) => Math.round(main.querySelector(id)!.getBoundingClientRect().top);
  expect(top("#code")).toBe(top("#spec"));
  main.remove();
});
