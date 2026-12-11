import { expect, test } from "vite-plus/test";
import { decode, encode } from "../web/link.ts";

test("the files of a crate read back from their fragment", async () => {
  const files = {
    "Cargo.toml": '[package.metadata.honig.api]\ndescriptions = ["shop.yaml"]\n',
    "shop.yaml": "openapi: 3.2.0\ninfo:\n  title: Honey ü\n  version: '1'\npaths: {}\n",
  };
  const fragment = await encode(files);
  expect(fragment).toMatch(/^[\w-]+$/);
  expect(await decode(fragment)).toEqual(files);
});

test("a file opened from an address keeps only the address", async () => {
  const url = "https://shop.example.com/openapi.yaml";
  const fragment = await encode({ "openapi.yaml": { url } });
  expect(await decode(fragment)).toEqual({ "openapi.yaml": { url } });
  expect(fragment.length).toBeLessThan(80);
});

test("a large description fits", async () => {
  const description = Array.from({ length: 50_000 }, (_, i) => `  p${i}: { type: string }`).join(
    "\n",
  );
  const fragment = await encode({ "big.yaml": description });
  expect((await decode(fragment))["big.yaml"]).toBe(description);
});

test("a fragment that is no crate fails", async () => {
  await expect(decode("not-a-crate")).rejects.toThrow();
});
