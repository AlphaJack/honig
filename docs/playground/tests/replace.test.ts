import { expect, test } from "vite-plus/test";
import markup from "../index.html?raw";
import { monaco } from "../web/editor.ts";

test("an example or an address replaces edited files only once you agree", async () => {
  document.body.innerHTML = new DOMParser().parseFromString(markup, "text/html").body.innerHTML;
  await import("../web/main.ts");
  const stats = document.getElementById("stats")!;
  await expect.poll(() => stats.textContent, { timeout: 60_000 }).toMatch(/lines/);
  const spec = monaco.editor.getEditors()[0]!;
  spec.trigger("keyboard", "type", { text: "# mine\n" });
  const asked: string[] = [];
  let agree = false;
  window.confirm = (message) => (asked.push(message ?? ""), agree);
  const example = document.getElementById("example") as HTMLSelectElement;
  example.value = "1";
  example.dispatchEvent(new Event("change"));
  document.getElementById("fetch")!.click();
  expect(asked).toHaveLength(2);
  expect(spec.getValue()).toContain("# mine");
  expect(example.value).toBe("");
  agree = true;
  example.value = "1";
  example.dispatchEvent(new Event("change"));
  expect(spec.getValue()).not.toContain("# mine");
  // The example that replaced them is not an edit: the next example asks nothing.
  example.value = "0";
  example.dispatchEvent(new Event("change"));
  expect(asked).toHaveLength(3);
});
