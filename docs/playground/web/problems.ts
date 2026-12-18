/** A diagnostic as the list orders it: its level, and its file and line when it has a place. */
export interface Problem {
  level: string;
  place: { file: string; line: number } | null;
}

/** The problems whose level is not in `hidden`: errors first, then by file and line. One without a place comes first. */
export function listed<T extends Problem>(problems: T[], hidden: ReadonlySet<string>): T[] {
  const order = (p: Problem) => (p.level === "error" ? 0 : 1);
  return problems
    .filter((p) => !hidden.has(p.level))
    .sort(
      (a, b) =>
        order(a) - order(b) ||
        (a.place?.file ?? "").localeCompare(b.place?.file ?? "") ||
        (a.place?.line ?? 0) - (b.place?.line ?? 0),
    );
}

/** Lets `element` act as a button: Tab reaches it, and a click, Enter or Space runs `action`. */
export function pressable(element: HTMLElement, action: () => void) {
  element.tabIndex = 0;
  element.setAttribute("role", "button");
  element.onclick = action;
  element.onkeydown = (e) => {
    if (e.key !== "Enter" && e.key !== " ") return;
    e.preventDefault();
    action();
  };
}
