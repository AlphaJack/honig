/** The list of `Cargo.toml` that a file with `text` joins: an Overlay has a top-level `overlay` key. */
export const listOf = (text: string) =>
  /^"?overlay"?\s*:/m.test(text.replace(/^\s*\{\s*/, "")) ? "overlays" : "descriptions";

/** Returns `name`, with `-2` before its extension as often as `taken` has it. */
export function freeName(name: string, taken: (name: string) => boolean) {
  while (taken(name)) name = name.replace(/(\.\w+)?$/, (ext) => `-2${ext}`);
  return name;
}

/**
 * The tab of a file of the crate: a button with its name opens it, and a second button, the ×, removes it when `remove`
 * is given. A dot shows the `level` of its worst problem.
 */
export function fileTab(
  name: string,
  on: boolean,
  level: string | undefined,
  open: () => void,
  remove?: () => void,
) {
  const tab = Object.assign(document.createElement("span"), {
    className: "source" + (on ? " on" : ""),
  });
  tab.append(Object.assign(document.createElement("button"), { textContent: name, onclick: open }));
  if (level)
    tab.append(Object.assign(document.createElement("span"), { className: "dot " + level }));
  if (remove) {
    const x = Object.assign(document.createElement("button"), {
      className: "x",
      textContent: "×",
      title: `Remove ${name}`,
      onclick: remove,
    });
    x.setAttribute("aria-label", `Remove ${name}`);
    tab.append(x);
  }
  return tab;
}
