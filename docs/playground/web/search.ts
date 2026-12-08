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
 * Where a Rust path such as `ops::pokemon_list::Request` is defined: each name whose path, with the file's module in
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
