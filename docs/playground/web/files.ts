/** The list of `Cargo.toml` that a file with `text` joins: an Overlay has a top-level `overlay` key. */
export const listOf = (text: string) =>
  /^"?overlay"?\s*:/m.test(text.replace(/^\s*\{\s*/, "")) ? "overlays" : "descriptions";

/** Returns `name`, with `-2` before its extension as often as `taken` has it. */
export function freeName(name: string, taken: (name: string) => boolean) {
  while (taken(name)) name = name.replace(/(\.\w+)?$/, (ext) => `-2${ext}`);
  return name;
}
