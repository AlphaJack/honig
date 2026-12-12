import { expect, test } from "vite-plus/test";
import { around, innermost } from "../web/source.ts";

const items = [
  { name: "list_products", source: { file: "shop.yaml", line: 11, end: 40 } },
  { name: "Product", source: { file: "shop.yaml", line: 373, end: 382 } },
  { name: "ProductFilter", source: { file: "shop.yaml", line: 20, end: 25 } },
  { name: "Api", source: null },
];

test("a line finds the innermost schema or operation around it", () => {
  expect(innermost(items, "shop.yaml", 375)?.name).toBe("Product");
  expect(innermost(items, "shop.yaml", 22)?.name).toBe("ProductFilter");
  expect(innermost(items, "shop.yaml", 30)?.name).toBe("list_products");
});

test("a line outside every item or in another file finds none", () => {
  expect(innermost(items, "shop.yaml", 5)).toBeNull();
  expect(innermost(items, "billing.yaml", 375)).toBeNull();
});

test("a line of a file finds the item whose code has it", () => {
  const structs = [
    { name: "Product", line: 3, code: "pub struct Product {\n    pub name: String,\n}" },
    { name: "Price", line: 8, code: "pub struct Price(u64);" },
  ];
  expect(around(structs, 4)?.name).toBe("Product");
  expect(around(structs, 8)?.name).toBe("Price");
  expect(around(structs, 2)).toBeNull();
  expect(around(structs, 6)).toBeNull();
});
