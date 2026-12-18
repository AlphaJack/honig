import { expect, test } from "vite-plus/test";
import { drawer } from "../web/drawer.ts";

// A list of files and items as the page renders it: a click on a file or an item selects it.
function crate() {
  const list = document.createElement("div");
  list.innerHTML = `<nav><button class="tab on">types.rs</button><button class="tab">client.rs</button></nav>
    <nav><button class="chip">Structs</button></nav>
    <ul><li role="option" title="Order" aria-selected="false"><em>struct</em>Order</li>
    <li role="option" title="Customer" aria-selected="false"><em>struct</em>Customer</li></ul>`;
  for (const tab of list.querySelectorAll(".tab"))
    tab.addEventListener("click", () => {
      for (const t of list.querySelectorAll(".tab")) t.classList.toggle("on", t === tab);
    });
  for (const li of list.querySelectorAll("li"))
    li.addEventListener("click", () => {
      for (const o of list.querySelectorAll("li"))
        o.setAttribute("aria-selected", String(o === li));
    });
  const button = document.createElement("button");
  button.append(document.createElement("span"));
  document.body.append(button, list);
  drawer(button, list);
  return { button, list, open: () => button.getAttribute("aria-expanded") };
}
const settle = () => new Promise((resolve) => setTimeout(resolve));

test("the button shows the open file, then the selected item", async () => {
  const { button, list } = crate();
  expect(button.textContent).toBe("types.rs");
  list.querySelector<HTMLElement>('[title="Customer"]')!.click();
  await settle();
  expect(button.textContent).toBe("types.rs › Customer");
  button.remove();
  list.remove();
});

test("picking a file or an item closes the list, a kind keeps it open", () => {
  const { button, list, open } = crate();
  button.click();
  expect(open()).toBe("true");
  list.querySelector<HTMLElement>(".chip")!.click();
  expect(open()).toBe("true");
  list.querySelectorAll<HTMLElement>(".tab")[1]!.click();
  expect(open()).toBe("false");
  button.click();
  list.querySelector<HTMLElement>('[title="Order"]')!.click();
  expect(open()).toBe("false");
  button.remove();
  list.remove();
});

test("Escape closes the list and returns to the button", () => {
  const { button, list, open } = crate();
  button.click();
  list.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
  expect(open()).toBe("false");
  expect(document.activeElement).toBe(button);
  button.remove();
  list.remove();
});
