import { useAudioEnergy } from '../../hooks/useAudioEnergy.ts';

const SHAPE = [0.4, 0.7, 1, 0.8, 0.5];

/** Mic level meter. Mounted only while listening, so polling stops with it. */
export function WaveformVisualizer() {
  const energy = useAudioEnergy(true);
  return (
    <span className="meter" aria-hidden="true">
      {SHAPE.map((weight, i) => (
        <i key={i} style={{ transform: `scaleY(${0.15 + 0.85 * energy * weight})` }} />
      ))}
    </span>
  );
}
