import { expect, test } from "vite-plus/test";
import { freeName, listOf } from "../web/files.ts";

test("an overlay in YAML or JSON joins the overlays, any other file the descriptions", () => {
  expect(listOf("overlay: 1.1.0\ninfo:\n  title: Fix\n")).toBe("overlays");
  expect(listOf('{\n  "overlay": "1.1.0",\n  "actions": []\n}')).toBe("overlays");
  expect(listOf("openapi: 3.2.0\ninfo:\n  title: Shop\n")).toBe("descriptions");
  expect(listOf("openapi: 3.2.0\npaths:\n  /overlay:\n    get: {}\n")).toBe("descriptions");
  expect(listOf("")).toBe("descriptions");
});

test("a file whose name is taken gets -2 before its extension", () => {
  const taken = new Set(["billing.yaml", "billing-2.yaml"]);
  expect(freeName("billing.yaml", (n) => taken.has(n))).toBe("billing-2-2.yaml");
  expect(freeName("orders.json", (n) => taken.has(n))).toBe("orders.json");
});
