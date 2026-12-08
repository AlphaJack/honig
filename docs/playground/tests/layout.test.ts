import { expect, test } from "vite-plus/test";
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
