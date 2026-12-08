import { expect, test } from "vite-plus/test";
import { exhausted } from "../web/memory.ts";

test("a memory that cannot double has run out", () => {
  const full = new WebAssembly.Memory({ initial: 3, maximum: 4 });
  expect(exhausted(full)).toBe(3 * 65536);
});

test("a memory that can double has room left", () => {
  expect(exhausted(new WebAssembly.Memory({ initial: 1, maximum: 100 }))).toBeNull();
});
