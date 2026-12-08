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

test("the page describes itself to search engines", () => {
  const doc = new DOMParser().parseFromString(page, "text/html");
  expect(doc.querySelector('meta[name="description"]')?.getAttribute("content")).toBeTruthy();
});

test("each section of the page has a heading", () => {
  const doc = new DOMParser().parseFromString(page, "text/html");
  expect(
    [...doc.querySelectorAll("section")].filter((s) => !s.querySelector("h1, h2, h3, h4, h5, h6")),
  ).toEqual([]);
});
