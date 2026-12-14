import { expect, test } from "vite-plus/test";
import { busyView } from "../web/busy.ts";

test("a run with a cancel shows a × that calls it", () => {
  const stats = document.createElement("div");
  let calls = 0;
  const stop = busyView(stats, "Generating", () => calls++);
  stats.querySelector<HTMLElement>("#cancel")!.click();
  stop();
  expect(calls).toBe(1);
});

test("a run without a cancel shows no ×", () => {
  const stats = document.createElement("div");
  const stop = busyView(stats, "Fetching");
  stop();
  expect(stats.querySelector("#cancel")).toBeNull();
  expect(stats.textContent).toContain("Fetching");
});
