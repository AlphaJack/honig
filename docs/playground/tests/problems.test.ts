import { expect, test } from "vite-plus/test";
import { listed } from "../web/problems.ts";

const problems = [
  { id: "price", level: "warning", place: { file: "shop.yaml", line: 120 } },
  { id: "total", level: "warning", place: { file: "billing.yaml", line: 40 } },
  { id: "customer", level: "error", place: { file: "shop.yaml", line: 300 } },
  { id: "orders", level: "warning", place: { file: "shop.yaml", line: 15 } },
  { id: "fetch", level: "error", place: null },
  { id: "invoice", level: "error", place: { file: "billing.yaml", line: 900 } },
];

test("errors come first, then each level sorts by file and line", () => {
  expect(listed(problems, new Set()).map((p) => p.id)).toEqual([
    "fetch",
    "invoice",
    "customer",
    "total",
    "orders",
    "price",
  ]);
});

test("a hidden level lists none of its problems", () => {
  expect(listed(problems, new Set(["warning"])).map((p) => p.id)).toEqual([
    "fetch",
    "invoice",
    "customer",
  ]);
  expect(listed(problems, new Set(["error", "warning"]))).toEqual([]);
});
