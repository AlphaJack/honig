// A zip archive (APPNOTE 6.3.10) of text files, each deflated: what the page downloads as a crate.

const CRC_TABLE = Uint32Array.from({ length: 256 }, (_, n) => {
  let c = n;
  for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
  return c >>> 0;
});

/** The CRC-32 of `bytes`, as a zip entry records it. */
export function crc32(bytes: Uint8Array): number {
  let c = 0xffffffff;
  for (const b of bytes) c = CRC_TABLE[(c ^ b) & 0xff]! ^ (c >>> 8);
  return (c ^ 0xffffffff) >>> 0;
}

async function deflated(bytes: Uint8Array) {
  const out = new Blob([bytes as BlobPart])
    .stream()
    .pipeThrough(new CompressionStream("deflate-raw"));
  return new Uint8Array(await new Response(out).arrayBuffer());
}

/** A little-endian record of 16 and 32 bit fields: `[value, bytes]` each. */
function record(fields: [number, 2 | 4][]) {
  const view = new DataView(new ArrayBuffer(fields.reduce((n, [, size]) => n + size, 0)));
  let at = 0;
  for (const [value, size] of fields) {
    if (size === 2) view.setUint16(at, value, true);
    else view.setUint32(at, value, true);
    at += size;
  }
  return new Uint8Array(view.buffer);
}

/** Returns a zip archive of `files`, a map of path to text, with every entry deflated and dated 1 January 1980. */
export async function zip(files: Record<string, string>): Promise<Blob> {
  const parts: Uint8Array[] = [];
  const central: Uint8Array[] = [];
  let offset = 0;
  const utf8 = new TextEncoder();
  for (const [path, text] of Object.entries(files)) {
    const name = utf8.encode(path);
    const raw = utf8.encode(text);
    const data = await deflated(raw);
    // Version 2.0, the UTF-8 name flag (bit 11), deflate (8), the DOS date of 1980-01-01, the CRC and the sizes.
    const common: [number, 2 | 4][] = [
      [20, 2],
      [0x0800, 2],
      [8, 2],
      [0, 2],
      [0x21, 2],
      [crc32(raw), 4],
      [data.length, 4],
      [raw.length, 4],
      [name.length, 2],
      [0, 2],
    ];
    const local = record([[0x04034b50, 4], ...common]);
    parts.push(local, name, data);
    // The central entry adds the version that made it, the comment, disk, attributes and where its local entry is.
    central.push(
      record([[0x02014b50, 4], [20, 2], ...common, [0, 2], [0, 2], [0, 2], [0, 4], [offset, 4]]),
      name,
    );
    offset += local.length + name.length + data.length;
  }
  const size = central.reduce((n, p) => n + p.length, 0);
  const count = Object.keys(files).length;
  const end = record([
    [0x06054b50, 4],
    [0, 2],
    [0, 2],
    [count, 2],
    [count, 2],
    [size, 4],
    [offset, 4],
    [0, 2],
  ]);
  return new Blob([...parts, ...central, end] as BlobPart[], { type: "application/zip" });
}

/** A generated module: its files by name, the directory they go to and the path of its root, `mod.rs`. */
export interface Module {
  files: { name: string; code: string }[];
  output: string;
  root: string;
}

/**
 * Returns the files of a crate under `dir/` as `cargo honig generate` leaves them: the sources (`Cargo.toml`, the
 * descriptions and the overlays), the module under its output with its root where `mod_rs` puts it, and the files of
 * your code under `src/`. An empty file of your code is left out.
 */
export function crateFiles(
  dir: string,
  sources: Record<string, string>,
  module: Module,
  yours: Record<string, string>,
): Record<string, string> {
  const files: Record<string, string> = {};
  for (const [name, text] of Object.entries(sources)) files[`${dir}/${name}`] = text;
  for (const f of module.files)
    files[`${dir}/${f.name === "mod.rs" ? module.root : `${module.output}/${f.name}`}`] = f.code;
  for (const [name, code] of Object.entries(yours)) if (code) files[`${dir}/src/${name}`] = code;
  return files;
}
