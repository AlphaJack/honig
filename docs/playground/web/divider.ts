const STORED = "honig-playground-left";

/**
 * Lets the divider `split` set the width of the left pane of `main` with a pointer or the arrow keys, and keeps that
 * width across visits. The left pane keeps at least 240 px and the right one 320 px.
 */
export function divider(split: HTMLElement, main: HTMLElement) {
  const box = () => main.getBoundingClientRect();
  const show = (left: number) =>
    split.setAttribute("aria-valuenow", String(Math.round((left / box().width) * 100)));
  const place = (x: number) => {
    const left = Math.round(Math.min(Math.max(x, 240), box().width - 320));
    document.body.style.setProperty("--left", `${left}px`);
    localStorage.setItem(STORED, String(left));
    show(left);
  };
  const stored = localStorage.getItem(STORED);
  if (stored) place(Number(stored));
  else show(split.getBoundingClientRect().left - box().left);

  split.addEventListener("keydown", (e) => {
    const by = e.key === "ArrowLeft" ? -16 : e.key === "ArrowRight" ? 16 : 0;
    if (!by) return;
    e.preventDefault();
    place(split.getBoundingClientRect().left - box().left + by);
  });
  split.addEventListener("pointerdown", (e) => {
    split.setPointerCapture(e.pointerId);
    split.classList.add("drag");
    document.body.classList.add("dragging");
    const move = (ev: PointerEvent) => place(ev.clientX - box().left);
    // A touch that the browser takes back, such as a scroll, ends with a cancel instead.
    const up = () => {
      split.removeEventListener("pointermove", move);
      split.removeEventListener("pointerup", up);
      split.removeEventListener("pointercancel", up);
      split.classList.remove("drag");
      document.body.classList.remove("dragging");
    };
    split.addEventListener("pointermove", move);
    split.addEventListener("pointerup", up);
    split.addEventListener("pointercancel", up);
  });
}
