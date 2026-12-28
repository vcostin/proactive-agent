export function Row({ label, value, warn = false }: { label: string; value: string; warn?: boolean }) {
  return (
    <div className="kv">
      <span className="muted">{label}</span>
      <span className={warn ? 'warn' : undefined}>{value}</span>
    </div>
  );
}
