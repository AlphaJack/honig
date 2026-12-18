/**
 * Lets `button` open and close `list` on a narrow screen, where the list covers the code. The button shows the open
 * file and the selected item; picking either, or Escape, closes the list.
 */
export function drawer(button: HTMLElement, list: HTMLElement) {
  const label = button.querySelector("span")!;
  const toggle = (open: boolean) => button.setAttribute("aria-expanded", String(open));
  const show = () => {
    const file = list.querySelector(".tab.on")?.firstChild?.textContent;
    const item = list.querySelector<HTMLElement>('[role="option"][aria-selected="true"]')?.title;
    label.textContent = [file, item].filter(Boolean).join(" › ");
  };
  new MutationObserver(show).observe(list, {
    subtree: true,
    childList: true,
    attributeFilter: ["aria-selected", "class"],
  });
  show();
  button.addEventListener("click", () => toggle(button.getAttribute("aria-expanded") !== "true"));
  list.addEventListener("click", (e) => {
    if ((e.target as HTMLElement).closest('.tab, [role="option"]')) toggle(false);
  });
  list.addEventListener("keydown", (e) => {
    if (e.key !== "Escape") return;
    toggle(false);
    button.focus();
  });
}
