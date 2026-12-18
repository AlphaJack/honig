import { expect, test } from "vite-plus/test";
import { page } from "vite-plus/test/browser";
import "../web/style.css";
import markup from "../index.html?raw";
import { createEditor, selectAll } from "../web/editor.ts";
import { panes } from "../web/panes.ts";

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

test("a narrow screen shows the description or the code, each as tall as the screen allows", async () => {
  await page.viewport(390, 700);
  const body = new DOMParser().parseFromString(markup, "text/html").body;
  const main = document.importNode(body.querySelector("main")!, true);
  const header = document.importNode(body.querySelector("header")!, true);
  const nav = header.querySelector<HTMLElement>("#panes")!;
  main.style.height = "500px";
  document.body.append(header, main);
  panes(nav);
  const height = (id: string) => Math.round(main.querySelector(id)!.getBoundingClientRect().height);
  expect(height("#spec")).toBeGreaterThan(300);
  expect(height("#code")).toBe(0);
  nav.querySelector<HTMLElement>('[data-pane="code"]')!.click();
  expect(height("#spec")).toBe(0);
  expect(height("#code")).toBeGreaterThan(300);
  nav.querySelector<HTMLElement>('[data-pane="spec"]')!.click();
  expect(height("#spec")).toBeGreaterThan(300);
  header.remove();
  main.remove();
  document.body.classList.remove("code");
});

test("a portrait tablet and a landscape phone show one pane at a time", async () => {
  for (const [width, height] of [
    [820, 1180],
    [844, 390],
  ]) {
    await page.viewport(width!, height!);
    const body = new DOMParser().parseFromString(markup, "text/html").body;
    const main = document.importNode(body.querySelector("main")!, true);
    main.style.height = `${height! - 100}px`;
    document.body.append(main);
    expect(Math.round(main.querySelector("#spec")!.getBoundingClientRect().width)).toBe(width);
    expect(main.querySelector("#code")!.getBoundingClientRect().height).toBe(0);
    main.remove();
  }
});

test("the header of a narrow screen fits its width", async () => {
  await page.viewport(320, 600);
  const body = new DOMParser().parseFromString(markup, "text/html").body;
  const header = document.importNode(body.querySelector("header")!, true);
  header.querySelector(".build")!.textContent = "0.0.8 (d1865bd4)";
  header.querySelector("#stats")!.textContent = "6 469 lines, 0 warnings in 0.2 s";
  document.body.append(header);
  expect(document.documentElement.scrollWidth).toBe(320);
  header.remove();
});

test("a narrow screen gives the code the pane and opens the list over it", async () => {
  await page.viewport(390, 700);
  const body = new DOMParser().parseFromString(markup, "text/html").body;
  const main = document.importNode(body.querySelector("main")!, true);
  main.style.height = "600px";
  document.body.append(main);
  document.body.classList.add("code");
  const box = (id: string) => main.querySelector(id)!.getBoundingClientRect();
  const crumb = main.querySelector<HTMLElement>("#crumb")!;
  expect(Math.round(box("#code").top)).toBe(Math.round(box("#crumb").bottom));
  expect(box("#list").height).toBe(0);
  crumb.setAttribute("aria-expanded", "true");
  expect(box("#list")).toEqual(box("#view"));
  main.remove();
  document.body.classList.remove("code");
});

test("the buttons of the editors sit beside the code, not over it", async () => {
  for (const [width, pane] of [
    [1200, ""],
    [390, "code"],
  ] as const) {
    await page.viewport(width, 700);
    document.body.className = pane;
    const body = new DOMParser().parseFromString(markup, "text/html").body;
    const main = document.importNode(body.querySelector("main")!, true);
    main.style.height = "600px";
    document.body.append(main);
    main.querySelector<HTMLElement>("#copy-file")!.hidden = false;
    const editors = [...main.querySelectorAll(".editor")].map((e) => e.getBoundingClientRect());
    const over = [...main.querySelectorAll<HTMLElement>(".select-all, #copy-file")]
      .map((button) => {
        button.style.display = "block";
        return button.getBoundingClientRect();
      })
      .filter((b) => b.width > 0)
      .filter((b) =>
        editors.some(
          (e) => b.left < e.right && e.left < b.right && b.top < e.bottom && e.top < b.bottom,
        ),
      );
    expect(over).toEqual([]);
    main.remove();
  }
  document.body.className = "";
});

test("a narrow screen shows the whole hint of the open tab", async () => {
  await page.viewport(390, 700);
  document.body.className = "code";
  const body = new DOMParser().parseFromString(markup, "text/html").body;
  const main = document.importNode(body.querySelector("main")!, true);
  main.style.height = "600px";
  document.body.append(main);
  const hint = main.querySelector<HTMLElement>("#hint")!;
  hint.textContent =
    "The root of the module: it declares the other files and re-exports the client, the server and the items of Honig.";
  expect(hint.scrollWidth).toBe(hint.clientWidth);
  expect(hint.scrollHeight).toBe(hint.clientHeight);
  main.remove();
  document.body.className = "";
});

test("the select all button selects the whole text of its editor", () => {
  const box = Object.assign(document.createElement("div"), {
    style: "width: 360px; height: 200px",
  });
  const button = document.createElement("button");
  document.body.append(box, button);
  const editor = createEditor(box, { value: "openapi: 3.2.0\ninfo:\n  title: Shop" });
  selectAll(button, editor);
  button.click();
  expect(editor.getModel()!.getValueInRange(editor.getSelection()!)).toBe(editor.getValue());
  editor.dispose();
  box.remove();
  button.remove();
});

test("the list shows the whole name of an item", async () => {
  await page.viewport(1200, 700);
  const list = Object.assign(document.createElement("div"), {
    className: "list",
    style: "width: 220px",
  });
  list.innerHTML =
    '<ul><li><em>operations.rs</em>create_product_export_for_warehouse<span class="hit">pub(crate) mod create_product_export_for_warehouse {</span></li></ul>';
  document.body.append(list);
  const li = list.querySelector("li")!;
  expect(li.scrollWidth).toBe(li.clientWidth);
  expect(li.getBoundingClientRect().height).toBeGreaterThan(40);
  list.remove();
});
