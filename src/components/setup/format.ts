/** Decimal units, as download pages and file managers show them. */
export function formatBytes(n: number): string {
  if (n >= 1e9) return `${(n / 1e9).toFixed(1)} GB`;
  return `${Math.ceil(n / 1e6)} MB`;
}
