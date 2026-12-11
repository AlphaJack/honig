/** Appends `option` to the listbox `list`, selected when `chosen`. */
export function addOption(list: HTMLElement, option: HTMLElement, chosen: boolean) {
  option.setAttribute("role", "option");
  option.id = `${list.id}-${list.children.length}`;
  option.setAttribute("aria-selected", String(chosen));
  if (chosen) list.setAttribute("aria-activedescendant", option.id);
  list.append(option);
}

/** Selects an option of the listbox `list` with the arrow keys, Home and End: the key clicks it, as a pointer does. */
export function listbox(list: HTMLElement) {
  list.addEventListener("keydown", (e) => {
    const options = [...list.querySelectorAll<HTMLElement>('[role="option"]')];
    const at = options.findIndex((o) => o.getAttribute("aria-selected") === "true");
    const moves: Record<string, number> = {
      ArrowDown: at + 1,
      ArrowUp: at - 1,
      Home: 0,
      End: options.length - 1,
    };
    const to = moves[e.key];
    if (to === undefined) return;
    e.preventDefault();
    options[to]?.click();
    list.querySelector('[aria-selected="true"]')?.scrollIntoView({ block: "nearest" });
  });
}
