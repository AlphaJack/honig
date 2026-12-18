import { expect, test } from "vite-plus/test";
import { createEditor } from "../web/editor.ts";

test("the gutter of a file of 99 lines is as wide as two digits need", async () => {
  const box = Object.assign(document.createElement("div"), {
    style: "width: 390px; height: 200px",
  });
  document.body.append(box);
  const editor = createEditor(box, { value: "openapi: 3.2.0\n".repeat(99) });
  await new Promise((resolve) => requestAnimationFrame(resolve));
  expect(editor.getLayoutInfo().contentLeft).toBeLessThanOrEqual(56);
  editor.dispose();
  box.remove();
});
