import { expect, test } from "vite-plus/test";
import { userEvent } from "vite-plus/test/browser";
import { createEditor } from "../web/editor.ts";
import { fileTab } from "../web/files.ts";
import { pressable } from "../web/problems.ts";

// An editor and the button after it in the order of Tab.
function editor() {
  const box = Object.assign(document.createElement("div"), {
    style: "width: 360px; height: 200px",
  });
  const next = Object.assign(document.createElement("button"), { textContent: "Next" });
  document.body.append(box, next);
  const created = createEditor(box, { value: "openapi: 3.2.0\ninfo:\n  title: Shop" });
  return { created, next, done: () => (created.dispose(), box.remove(), next.remove()) };
}
const mac = /Mac/.test(navigator.platform);

test("a shortcut lets Tab leave the editor of a description, and a second one lets it indent again", async () => {
  const { created, next, done } = editor();
  const toggle = mac ? "{Control>}{Shift>}m{/Shift}{/Control}" : "{Control>}m{/Control}";
  created.focus();
  await userEvent.keyboard(toggle);
  await userEvent.keyboard("{Tab}");
  expect(document.activeElement).toBe(next);
  created.focus();
  await userEvent.keyboard(toggle);
  await userEvent.keyboard("{Tab}");
  expect(created.hasTextFocus()).toBe(true);
  done();
});

test("the × of a file is a button of its own, beside the one that opens the file", async () => {
  const removed: string[] = [];
  const tab = fileTab(
    "billing.yaml",
    false,
    "error",
    () => {},
    () => removed.push("billing.yaml"),
  );
  document.body.append(tab);
  const x = tab.querySelector<HTMLElement>(".x")!;
  expect(x.tagName).toBe("BUTTON");
  expect(x.parentElement!.closest("button")).toBeNull();
  x.focus();
  await userEvent.keyboard("{Enter}");
  expect(removed).toEqual(["billing.yaml"]);
  tab.remove();
});

test("Tab reaches a problem, and Enter or Space opens it", async () => {
  const before = Object.assign(document.createElement("button"), { textContent: "Copy all" });
  const row = document.createElement("div");
  let opened = 0;
  pressable(row, () => opened++);
  document.body.append(before, row);
  before.focus();
  await userEvent.keyboard("{Tab}");
  expect(document.activeElement).toBe(row);
  await userEvent.keyboard("{Enter}");
  await userEvent.keyboard(" ");
  expect(opened).toBe(2);
  before.remove();
  row.remove();
});
