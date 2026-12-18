import { expect, test } from "vite-plus/test";
import { page } from "vite-plus/test/browser";
import "../web/style.css";
import markup from "../index.html?raw";

test("each hint of a file or a kind fits one line of a phone", async () => {
  await page.viewport(390, 800);
  document.body.innerHTML = new DOMParser().parseFromString(markup, "text/html").body.innerHTML;
  await import("../web/main.ts");
  const hint = document.getElementById("hint")!;
  await expect
    .poll(() => document.getElementById("stats")!.textContent, { timeout: 60_000 })
    .toMatch(/lines/);
  // The hint as one line in the font of the hint row: the 366 px between its paddings on a phone 390 px wide.
  const probe = Object.assign(document.createElement("span"), { className: "hint" });
  Object.assign(probe.style, { position: "absolute", whiteSpace: "nowrap", padding: "0" });
  document.body.append(probe);
  const wide: string[] = [];
  const measure = () => {
    probe.textContent = hint.textContent;
    if (probe.getBoundingClientRect().width > 366) wide.push(hint.textContent!);
  };
  const tabs = () => [...document.querySelectorAll<HTMLElement>("#files .tab, #yours .tab")];
  for (let i = 0; i < tabs().length; i++) {
    tabs()[i]!.click();
    measure();
    for (let k = 0; k < document.querySelectorAll("#kinds .chip").length; k++) {
      document.querySelectorAll<HTMLElement>("#kinds .chip")[k]!.click();
      measure();
      document.querySelectorAll<HTMLElement>("#kinds .chip")[k]!.click();
    }
  }
  expect(wide).toEqual([]);
});
