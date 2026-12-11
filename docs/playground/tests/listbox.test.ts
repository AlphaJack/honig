import { expect, test } from "vite-plus/test";
import { addOption, listbox } from "../web/listbox.ts";

// A list of orders whose click on an option selects it, as the page's list of items does.
function orders(chosen: number) {
  const list = Object.assign(document.createElement("ul"), { id: "orders" });
  const render = (at: number) => {
    list.innerHTML = "";
    for (const [n, name] of ["create_order", "get_order", "list_orders"].entries()) {
      const li = Object.assign(document.createElement("li"), { textContent: name });
      li.onclick = () => render(n);
      addOption(list, li, n === at);
    }
  };
  render(chosen);
  listbox(list);
  document.body.append(list);
  return list;
}

const press = (list: HTMLElement, key: string) =>
  list.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true }));
const current = (list: HTMLElement) =>
  document.getElementById(list.getAttribute("aria-activedescendant")!)?.textContent;

test("the arrow keys select the next and the previous option", () => {
  const list = orders(0);
  press(list, "ArrowDown");
  expect(current(list)).toBe("get_order");
  press(list, "ArrowUp");
  expect(current(list)).toBe("create_order");
  press(list, "ArrowUp");
  expect(current(list)).toBe("create_order");
  list.remove();
});

test("Home and End select the first and the last option", () => {
  const list = orders(1);
  press(list, "End");
  expect(current(list)).toBe("list_orders");
  expect(list.querySelector('[aria-selected="true"]')?.textContent).toBe("list_orders");
  press(list, "Home");
  expect(current(list)).toBe("create_order");
  list.remove();
});
