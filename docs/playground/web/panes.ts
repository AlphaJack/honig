/** Lets the buttons of `nav` pick the pane that a narrow screen shows: the description or the code. */
export function panes(nav: HTMLElement) {
  nav.addEventListener("click", (e) => {
    const button = (e.target as HTMLElement).closest<HTMLElement>("button[data-pane]");
    if (!button) return;
    document.body.classList.toggle("code", button.dataset.pane === "code");
    for (const b of nav.querySelectorAll("button"))
      b.setAttribute("aria-pressed", String(b === button));
  });
}
