import { expect, test } from "vite-plus/test";
import { ordered, tally } from "../web/outline.ts";

test("each kind counts its items, in the order of the kinds", () => {
  const items = ["struct", "enum", "struct", null, "operation"].map((kind) => ({ kind }));
  expect(tally(items, ["operation", "struct", "enum", "union"])).toEqual([
    ["operation", 1],
    ["struct", 2],
    ["enum", 1],
  ]);
});

test("the operations come after the other items, each part sorted by name", () => {
  const items = [
    { kind: "operation", name: "stat_list" },
    { kind: "tags", name: "tags" },
    { kind: "operation", name: "region_retrieve" },
    { kind: "other", name: "SERVERS" },
  ];
  expect(ordered(items).map((i) => i.name)).toEqual([
    "SERVERS",
    "tags",
    "region_retrieve",
    "stat_list",
  ]);
});
