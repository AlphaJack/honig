import { expect, test } from "vite-plus/test";
import { definitions, every, narrow, skipper } from "../web/search.ts";

const operations = {
  name: "operations.rs",
  definitions: [
    { path: "list_products", line: 1 },
    { path: "list_products::HandlerRequest", line: 2 },
    { path: "get_product", line: 5 },
    { path: "get_product::HandlerRequest", line: 6 },
  ],
};
const client = { name: "client.rs", definitions: [{ path: "Client::get_product", line: 9 }] };
const server = { name: "server.rs", definitions: [{ path: "Api::get_product", line: 3 }] };

test("a path finds the name that it ends with", () => {
  expect(definitions([operations, client], "ops::get_product::HandlerRequest")).toEqual([
    { file: "operations.rs", at: 5 },
  ]);
});

test("a path from the crate finds the item of its module", () => {
  expect(definitions([operations, client], "api::operations::list_products")).toEqual([
    { file: "operations.rs", at: 0 },
  ]);
});

test("a method is found under its type", () => {
  expect(definitions([operations, client], "Client::get_product")).toEqual([
    { file: "client.rs", at: 8 },
  ]);
});

test("a trait is a segment of the path, not the api module", () => {
  expect(definitions([operations, client, server], "Api::get_product")).toEqual([
    { file: "server.rs", at: 2 },
  ]);
});

test("a word without a path defines nothing", () => {
  expect(definitions([operations, client], "Request")).toEqual([]);
});

test("the search skips the lines without the longest word, except those of an item whose name holds it", () => {
  const code = "struct Order\nid\nstruct CustomerEmail\nid\nstruct Price\ncustomer email\n";
  const lines = code.split("\n");
  const offsets = lines.map((_, i) => lines.slice(0, i).join("\n").length + (i && 1));
  const next = skipper(
    {
      text: code.toLowerCase(),
      offsets,
      starts: [0, 2, 4],
      names: ["order", "customer email", "price"],
    },
    "customer",
  );
  const visited = [];
  for (let n = next(0); n < lines.length; n = next(n + 1)) visited.push(n);
  expect(visited).toEqual([2, 3, 5]);
});

test("the search goes to the lines that every word lets through", () => {
  const lines = [1, 3, 4, 7];
  const after = (allowed: number[]) => (n: number) => allowed.find((l) => l >= n) ?? 10;
  const next = every([after(lines), after([3, 5, 7, 9])]);
  expect([next(0), next(4), next(8)]).toEqual([3, 7, 10]);
});

const kinds = [
  { id: "struct", files: ["types.rs"] },
  { id: "enum", files: ["types.rs", "operations.rs"] },
];
const hits = [
  { file: "file:types.rs", kind: "struct" },
  { file: "file:types.rs", kind: "enum" },
  { file: "file:operations.rs", kind: "enum" },
  { file: "file:operations.rs", kind: "operation" },
  { file: "file:client.rs", kind: null },
  { file: "yours:main.rs", kind: null },
];

test("a file tab keeps the hits in its file", () => {
  expect(narrow(hits, "file:operations.rs", kinds)).toEqual([hits[2], hits[3]]);
  expect(narrow(hits, "yours:main.rs", kinds)).toEqual([hits[5]]);
});

test("a kind tab keeps the hits of its items in its files", () => {
  expect(narrow(hits, "enum", kinds)).toEqual([hits[1], hits[2]]);
  expect(narrow(hits, "struct", kinds)).toEqual([hits[0]]);
});

test("the file tabs share every hit of all", () => {
  const files = ["file:types.rs", "file:operations.rs", "file:client.rs", "yours:main.rs"];
  const counts = files.map((f) => narrow(hits, f, kinds).length);
  expect(counts.reduce((a, b) => a + b)).toBe(narrow(hits, "all", kinds).length);
});
