import { expect, test } from "vite-plus/test";
import { page } from "vite-plus/test/browser";
import "../web/style.css";
import markup from "../index.html?raw";
import { monaco } from "../web/editor.ts";
import shelfLabels from "../../../tests/fixtures/asyncapi/shelf-labels.yaml?raw";

test("each file and kind has a hint that fits one line of a phone", async () => {
  await page.viewport(390, 800);
  document.body.innerHTML = new DOMParser().parseFromString(markup, "text/html").body.innerHTML;
  await import("../web/main.ts");
  const hint = document.getElementById("hint")!;
  const files = () => [...document.querySelectorAll<HTMLElement>("#files .tab, #yours .tab")];
  const chips = () => [...document.querySelectorAll<HTMLElement>("#kinds .chip")];
  // The hint as one line in the font of the hint row: the 366 px between its paddings on a phone 390 px wide.
  const probe = Object.assign(document.createElement("span"), { className: "hint" });
  Object.assign(probe.style, { position: "absolute", whiteSpace: "nowrap", padding: "0" });
  document.body.append(probe);
  const bad: string[] = [];
  const measure = (tab: string) => {
    probe.textContent = hint.textContent;
    if (!hint.textContent) bad.push(`${tab}: no hint`);
    else if (probe.getBoundingClientRect().width > 366) bad.push(`${tab}: ${hint.textContent}`);
  };
  const check = async (file: string) => {
    await expect
      .poll(() => files().map((f) => f.firstChild!.textContent), { timeout: 60_000 })
      .toContain(file);
    for (let i = 0; i < files().length; i++) {
      files()[i]!.click();
      measure(files()[i]!.firstChild!.textContent!);
      for (let k = 0; k < chips().length; k++) {
        chips()[k]!.click();
        measure(chips()[k]!.firstChild!.textContent!);
        chips()[k]!.click();
      }
    }
  };
  // The example has operations; a description with text and binary messages has channels too.
  await check("operations.rs");
  const spec = monaco.editor.getEditors()[0]!;
  spec.executeEdits("test", [{ range: spec.getModel()!.getFullModelRange(), text: shelfLabels }]);
  await check("channels.rs");
  expect(bad).toEqual([]);
});
