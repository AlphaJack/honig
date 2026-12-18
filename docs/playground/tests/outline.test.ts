import { expect, test } from "vite-plus/test";
import { opening, ordered, tally, wordBreaks } from "../web/outline.ts";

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

test("the page opens your server, else your first file, else the root of the module", () => {
  const generated = ["file:mod.rs", "file:types.rs", "file:server.rs"];
  expect(opening([...generated, "yours:main.rs", "yours:server.rs"])).toBe("yours:server.rs");
  expect(opening([...generated, "yours:main.rs", "yours:client.rs"])).toBe("yours:main.rs");
  expect(opening(generated)).toBe("file:mod.rs");
});

test("a name may break after each _ and :: and before each word of camel case", () => {
  const words = (name: string) =>
    wordBreaks(name)
      .filter((n) => n.nodeName !== "WBR")
      .map((n) => n.textContent);
  expect(words("create_product_export")).toEqual(["create_", "product_", "export"]);
  expect(words("ProductEventRequest")).toEqual(["Product", "Event", "Request"]);
  expect(words("ops::list_products::Request")).toEqual(["ops::", "list_", "products::", "Request"]);
  expect(wordBreaks("Order").length).toBe(1);
});
