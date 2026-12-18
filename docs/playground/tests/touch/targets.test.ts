import { expect, test } from "vite-plus/test";
import { page } from "vite-plus/test/browser";
import "../../web/style.css";
import markup from "../../index.html?raw";

// The page with one of each control that main.ts adds: a file of the crate, a generated file, a kind, an item and the
// problems bar.
function phone() {
  const body = new DOMParser().parseFromString(markup, "text/html").body;
  const header = document.importNode(body.querySelector("header")!, true);
  const main = document.importNode(body.querySelector("main")!, true);
  main.querySelector("#sources")!.innerHTML =
    '<button class="source on">internal.yaml<span class="x">×</span></button><button id="add">+</button>';
  main.querySelector("#files")!.innerHTML = '<button class="tab on">types.rs</button>';
  main.querySelector("#kinds")!.innerHTML =
    '<button class="chip">Structs <small>15</small></button>';
  main.querySelector("#items")!.innerHTML = '<li role="option"><em>struct</em>Order</li>';
  main.querySelector<HTMLElement>("#problems")!.hidden = false;
  for (const level of main.querySelectorAll("#problems .level")) level.textContent = "1 error";
  main.style.height = "700px";
  document.body.append(header, main);
  return { header, main };
}

test("each control that a finger taps is at least 32 px wide and high", async () => {
  await page.viewport(1180, 820);
  const { header, main } = phone();
  const small = [
    ...document.querySelectorAll<HTMLElement>("header a, button, select, input, li, .x"),
  ]
    .filter((e) => e.closest("header, main") && e.getClientRects().length)
    .filter((e) => !e.closest("#code, #spec"))
    .map((e) => ({ e, box: e.getBoundingClientRect() }))
    .filter(({ box }) => box.width < 32 || box.height < 32)
    .map(
      ({ e, box }) =>
        `${e.id || e.className || e.tagName} ${Math.round(box.width)}x${Math.round(box.height)}`,
    );
  expect(small).toEqual([]);
  header.remove();
  main.remove();
});

test("each field has text of 16 px, so that iOS does not zoom into it", async () => {
  await page.viewport(390, 800);
  const { header, main } = phone();
  const field = Object.assign(document.createElement("input"), { id: "add-name" });
  main.querySelector("#sources")!.append(field);
  const sizes = [...document.querySelectorAll("select, input")].map(
    (e) => `${e.id} ${getComputedStyle(e).fontSize}`,
  );
  expect(sizes.filter((s) => !s.endsWith(" 16px"))).toEqual([]);
  header.remove();
  main.remove();
});
