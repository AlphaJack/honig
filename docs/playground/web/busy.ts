/**
 * Shows `label` in `stats` with a spinner and the seconds since now. With `cancel`, a red × beside them calls it.
 * Returns the function that stops the count.
 */
export function busyView(stats: HTMLElement, label: string, cancel?: () => void): () => void {
  const t0 = performance.now();
  stats.innerHTML = '<span class="spinner"></span><span></span>';
  const text = stats.lastChild!;
  const tick = () => {
    text.textContent = `${label} ${((performance.now() - t0) / 1000).toFixed(1)} s`;
  };
  tick();
  const timer = window.setInterval(tick, 100);
  if (cancel) {
    const x = Object.assign(document.createElement("button"), {
      id: "cancel",
      textContent: "×",
      title: "Cancel this run",
      onclick: cancel,
    });
    x.setAttribute("aria-label", "Cancel this run");
    stats.append(x);
  }
  return () => clearInterval(timer);
}
