/** A generated file with the names it defines, as the generator lists them: `pokemon_list::Request` at its line. */
export interface Searched {
  name: string;
  definitions: { path: string; line: number }[];
}

/** The line, from 0, of a file that defines a name. */
export interface Definition {
  file: string;
  at: number;
}

// The names by which the scaffold refers to the files of the module.
const ALIASES: Record<string, string> = { ops: "operations" };

/**
 * Where a Rust path such as `ops::pokemon_list::HandlerRequest` is defined: each name whose path, with the file's module in
 * front, ends with the query's. `crate::`, `super::`, `self::` and `api::` in front add nothing. A query without `::` defines
 * nothing.
 */
export function definitions(files: Searched[], query: string): Definition[] {
  if (!query.includes("::")) return [];
  const segments = query.split("::").map((s) => s.trim());
  while (["crate", "super", "self", "api"].includes(segments[0] ?? "")) segments.shift();
  const path = segments.map((s) => (ALIASES[s] ?? s).toLowerCase());
  if (!path.length) return [];
  const found: Definition[] = [];
  for (const f of files) {
    const module = f.name.replace(/\.rs$/, "");
    for (const d of f.definitions) {
      const full = [module, ...d.path.toLowerCase().split("::")];
      if (path.every((s, i) => full[full.length - path.length + i] === s))
        found.push({ file: f.name, at: d.line - 1 });
    }
  }
  return found;
}

/** A hit of the search: the tab of its file, such as `file:types.rs` or `yours:main.rs`, and the kind of its item. */
export interface Hit {
  file: string;
  kind: string | null;
}

/**
 * The hits that the tab `tab` shows: `all` every hit, a file tab those in its file, and a kind tab those of an item of
 * its kind in one of its files.
 */
export function narrow<H extends Hit>(
  hits: H[],
  tab: string,
  kinds: { id: string; files: string[] }[],
): H[] {
  if (tab === "all") return hits;
  const kind = kinds.find((k) => k.id === tab);
  return hits.filter((h) =>
    kind ? h.kind === tab && kind.files.some((f) => h.file === "file:" + f) : h.file === tab,
  );
}

/** A generated file as the search scans it: its text in lower case, where each line starts, and its items. */
export interface Scanned {
  text: string;
  offsets: number[];
  // The first line, from 0, of each item, and its name in lower case words.
  starts: number[];
  names: string[];
}

/**
 * Returns where the next line from a line `n` on may match a query that holds the word `probe`: a line that
 * holds it, or a line of an item whose name holds it. The other lines lack a word of the query, so the search skips
 * them. The end is the number of lines.
 */
export function skipper(f: Scanned, probe: string): (n: number) => number {
  const end = f.offsets.length;
  const named = f.names.flatMap((name, i) => (name.includes(probe) ? [i] : []));
  const last = (i: number) => f.starts[i + 1] ?? end;
  let j = 0;
  return (n) => {
    while (j < named.length && last(named[j]!) <= n) j++;
    const item = j < named.length ? f.starts[named[j]!]! : end;
    if (item <= n) return n;
    const at = f.text.indexOf(probe, f.offsets[n]);
    if (at < 0) return item;
    // The line of `at`: the last one that starts at or before it.
    let [lo, hi] = [n, end - 1];
    while (lo < hi) {
      const mid = (lo + hi + 1) >> 1;
      if (f.offsets[mid]! <= at) lo = mid;
      else hi = mid - 1;
    }
    return Math.min(lo, item);
  };
}

/**
 * Returns where the next line from a line `n` on may match every word: the first line that each of `skips`, one per
 * word, lets through. A line that one of them skips lacks that word.
 */
export function every(skips: ((n: number) => number)[]): (n: number) => number {
  return (n) => {
    for (let moved = true; moved;) {
      moved = false;
      for (const skip of skips) {
        const next = skip(n);
        if (next > n) [n, moved] = [next, true];
      }
    }
    return n;
  };
}
