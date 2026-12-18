import { expect, test } from "vite-plus/test";
import { page } from "vite-plus/test/browser";
import "../web/style.css";
import { divider } from "../web/divider.ts";

// The panes of the page in a main of 1000 px.
function panes() {
  const main = Object.assign(document.createElement("main"), { style: "width: 1000px" });
  main.innerHTML = `<div class="pane"></div><div id="split"></div><div class="pane"></div>`;
  document.body.append(main);
  const split = main.querySelector<HTMLElement>("#split")!;
  divider(split, main);
  return { main, split };
}

const press = (split: HTMLElement, key: string) =>
  split.dispatchEvent(new KeyboardEvent("keydown", { key, cancelable: true }));
const left = () => document.body.style.getPropertyValue("--left");

test("the arrow keys move the divider within its limits", async () => {
  await page.viewport(1200, 600);
  localStorage.clear();
  document.body.style.removeProperty("--left");
  const { main, split } = panes();
  expect(split.getAttribute("aria-valuenow")).toBe("40");
  press(split, "ArrowRight");
  expect(left()).toBe("416px");
  for (let n = 0; n < 40; n++) press(split, "ArrowRight");
  expect(left()).toBe("680px");
  for (let n = 0; n < 40; n++) press(split, "ArrowLeft");
  expect(left()).toBe("240px");
  expect(split.getAttribute("aria-valuenow")).toBe("24");
  main.remove();
});

test("the width of the left pane comes back on the next visit", async () => {
  await page.viewport(1200, 600);
  localStorage.clear();
  document.body.style.removeProperty("--left");
  const { main, split } = panes();
  press(split, "ArrowLeft");
  main.remove();
  document.body.style.removeProperty("--left");
  panes();
  expect(left()).toBe("384px");
});

test("a width stored in a wider window leaves the right pane 320 px", async () => {
  await page.viewport(1200, 600);
  localStorage.clear();
  document.body.style.removeProperty("--left");
  const { main, split } = panes();
  for (let n = 0; n < 40; n++) press(split, "ArrowRight");
  main.style.width = "700px";
  expect(main.lastElementChild!.getBoundingClientRect().width).toBe(320);
  main.remove();
});

test("a touch drag moves the divider and a cancelled one ends", async () => {
  await page.viewport(1200, 600);
  const { main, split } = panes();
  expect(getComputedStyle(split).touchAction).toBe("none");
  split.setPointerCapture = () => {};
  split.dispatchEvent(new PointerEvent("pointerdown", { pointerId: 1, pointerType: "touch" }));
  expect(document.body.classList.contains("dragging")).toBe(true);
  split.dispatchEvent(new PointerEvent("pointercancel", { pointerId: 1, pointerType: "touch" }));
  expect(document.body.classList.contains("dragging")).toBe(false);
  main.remove();
});
