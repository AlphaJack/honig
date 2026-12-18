/**
 * Returns how many of `items` each kind has, in the order of `kinds`. A kind with no item is left out, and so is an
 * item of no kind or of a kind outside `kinds`.
 */
export function tally(items: { kind: string | null }[], kinds: string[]): [string, number][] {
  const counts = new Map<string, number>();
  for (const { kind } of items) if (kind != null) counts.set(kind, (counts.get(kind) ?? 0) + 1);
  return kinds.flatMap((k) => (counts.has(k) ? [[k, counts.get(k)!] as [string, number]] : []));
}

/**
 * Returns `items` sorted by name, the operations after the other items: a file of operations lists its few other
 * items first, where they are not lost among the operations.
 */
export function ordered<T extends { kind: string; name: string }>(items: T[]): T[] {
  const last = (i: T) => (i.kind === "operation" ? 1 : 0);
  return [...items].sort((a, b) => last(a) - last(b) || a.name.localeCompare(b.name));
}

/** Returns the tab of `tabs` that the page opens: your `server.rs`, else the first file of yours, else `mod.rs`. */
export function opening(tabs: string[]): string {
  return (
    tabs.find((t) => t === "yours:server.rs") ??
    tabs.find((t) => t.startsWith("yours:")) ??
    "file:mod.rs"
  );
}

/** Returns `name` with a break opportunity after each `_` and `::` and before each word of a camel-case name. */
export function wordBreaks(name: string): Node[] {
  return name
    .split(/(?<=_|::)|(?<=[a-z0-9])(?=[A-Z])/)
    .flatMap((word, i) => (i ? [document.createElement("wbr"), word] : [word]))
    .map((part) => (typeof part === "string" ? document.createTextNode(part) : part));
}
