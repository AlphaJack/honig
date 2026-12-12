/** Where the schema or the operation of a generated item is in a description: its lines, from 1. */
export interface Source {
  file: string;
  line: number;
  end: number;
}

/** Returns the item whose schema or operation is the innermost one around `line`, from 1, of `file`. */
export function innermost<T extends { source?: Source | null }>(
  items: T[],
  file: string,
  line: number,
): T | null {
  let found: T | null = null;
  let size = Infinity;
  for (const item of items) {
    const s = item.source;
    if (!s || s.file !== file || line < s.line || line > s.end || s.end - s.line >= size) continue;
    found = item;
    size = s.end - s.line;
  }
  return found;
}

/** Returns the item of a file whose code has `line`, from 1. The items are in the order of their lines. */
export function around<T extends { line: number; code: string }>(
  items: T[],
  line: number,
): T | null {
  const item = items.findLast((i) => i.line <= line);
  return item && line < item.line + item.code.split("\n").length ? item : null;
}
