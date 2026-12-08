/** Returns `ms` in seconds with one decimal, `2.5 s`: short and long runs line up in the same unit. */
export function seconds(ms: number): string {
  return `${(ms / 1000).toFixed(1)} s`;
}
