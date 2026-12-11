import { expect, test } from "vite-plus/test";
import { crateFiles, crc32, zip } from "../web/zip.ts";

test("the checksum is CRC-32", () => {
  expect(crc32(new TextEncoder().encode("123456789"))).toBe(0xcbf43926);
});

// Reads an archive back through its central directory, as an unzip tool does.
async function unzip(blob: Blob) {
  const bytes = new Uint8Array(await blob.arrayBuffer());
  const view = new DataView(bytes.buffer);
  const end = bytes.length - 22;
  expect(view.getUint32(end, true)).toBe(0x06054b50);
  const files: Record<string, string> = {};
  let at = view.getUint32(end + 16, true);
  for (let i = 0; i < view.getUint16(end + 10, true); i++) {
    expect(view.getUint32(at, true)).toBe(0x02014b50);
    const [size, length] = [view.getUint32(at + 20, true), view.getUint16(at + 28, true)];
    const crc = view.getUint32(at + 16, true);
    const name = new TextDecoder().decode(bytes.subarray(at + 46, at + 46 + length));
    const local = view.getUint32(at + 42, true);
    const start = local + 30 + view.getUint16(local + 26, true) + view.getUint16(local + 28, true);
    const data = bytes.subarray(start, start + size);
    const out = new Blob([data]).stream().pipeThrough(new DecompressionStream("deflate-raw"));
    const raw = new Uint8Array(await new Response(out).arrayBuffer());
    expect(crc32(raw)).toBe(crc);
    files[name] = new TextDecoder().decode(raw);
    at += 46 + length;
  }
  return files;
}

test("an archive lists each file with its text", async () => {
  const files = {
    "Cargo.toml": '[package]\nname = "shop"\n',
    "src/api/mod.rs": "pub mod types;\n",
    "src/api/types.rs": "/// Honey ü\npub struct Jar;\n".repeat(200),
  };
  expect(await unzip(await zip(files))).toEqual(files);
});

test("a crate puts the root of its module where mod_rs says", () => {
  const module = (root: string) => ({
    files: [
      { name: "mod.rs", code: "pub mod types;" },
      { name: "types.rs", code: "pub struct Jar;" },
    ],
    output: "src/api",
    root,
  });
  const sources = { "Cargo.toml": "[package]", "shop.yaml": "openapi: 3.2.0" };
  const yours = { "main.rs": "mod api;", "client.rs": "" };
  expect(Object.keys(crateFiles("shop", sources, module("src/api/mod.rs"), yours))).toEqual([
    "shop/Cargo.toml",
    "shop/shop.yaml",
    "shop/src/api/mod.rs",
    "shop/src/api/types.rs",
    "shop/src/main.rs",
  ]);
  expect(Object.keys(crateFiles("shop", sources, module("src/api.rs"), {}))).toContain(
    "shop/src/api.rs",
  );
});
