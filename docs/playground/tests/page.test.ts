import { expect, test } from "vite-plus/test";
import page from "../index.html?raw";

test("each field of the page has a name for screen readers", () => {
  const doc = new DOMParser().parseFromString(page, "text/html");
  const unnamed = [...doc.querySelectorAll("input, select, textarea")]
    .filter(
      (field) =>
        !field.getAttribute("aria-label") && !doc.querySelector(`label[for="${field.id}"]`),
    )
    .map((field) => field.id);
  expect(unnamed).toEqual([]);
});
