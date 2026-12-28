import type { MemoryStats as Stats } from '../../types.ts';
import { Row } from './Row.tsx';

const time = (iso: string | null) => iso ? new Date(iso).toLocaleTimeString('en-GB') : '—';

export function MemoryStats({ stats }: { stats: Stats }) {
  return (
    <>
      <Row label="turns" value={String(stats.episodic_count)} />
      <Row label="facts" value={String(stats.semantic_count)} />
      <Row label="last write" value={time(stats.last_write)} />
      <Row label="last distillation" value={time(stats.last_distillation)} />
      <Row label="embed latency" value={`${stats.last_embed_latency_ms} ms`} warn={stats.last_embed_latency_ms > 500} />
    </>
  );
}
