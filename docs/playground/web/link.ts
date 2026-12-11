/** A file of a crate in a link: its text, or the address it was opened from and not edited since. */
export type Linked = string | { url: string };

async function through(bytes: Uint8Array, stream: GenericTransformStream) {
  const out = new Blob([bytes as BlobPart]).stream().pipeThrough(stream);
  return new Uint8Array(await new Response(out).arrayBuffer());
}

/** Returns the files of a crate as the fragment of a link: their JSON, deflated, in base64url. */
export async function encode(files: Record<string, Linked>): Promise<string> {
  const json = new TextEncoder().encode(JSON.stringify(files));
  const packed = await through(json, new CompressionStream("deflate-raw"));
  // In chunks: one spread of a large array overflows the call stack.
  let text = "";
  for (let at = 0; at < packed.length; at += 0x8000)
    text += String.fromCharCode(...packed.subarray(at, at + 0x8000));
  return btoa(text).replaceAll("+", "-").replaceAll("/", "_").replace(/=+$/, "");
}

/** Returns the files that `encode` wrote into `fragment`. Fails when it is not such a fragment. */
export async function decode(fragment: string): Promise<Record<string, Linked>> {
  const text = atob(fragment.replaceAll("-", "+").replaceAll("_", "/"));
  const packed = Uint8Array.from(text, (c) => c.charCodeAt(0));
  const json = await through(packed, new DecompressionStream("deflate-raw"));
  return JSON.parse(new TextDecoder().decode(json)) as Record<string, Linked>;
}
