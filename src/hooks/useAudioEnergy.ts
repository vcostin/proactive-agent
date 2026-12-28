import { useEffect, useState } from 'react';
import { api } from '../ipc.ts';

/** Polls the live mic level (0–1) while listening. */
export function useAudioEnergy(listening: boolean) {
  const [energy, setEnergy] = useState(0);

  useEffect(() => {
    if (!listening) return;
    let active = true;
    let timer: number | undefined;
    const poll = async () => {
      try {
        const raw = await api.getAudioEnergy();
        // Raw RMS is about 0.001–0.05; sqrt gives a natural response curve.
        if (active) setEnergy(Math.min(1, Math.sqrt(raw) * 4));
      } catch { /* the meter is cosmetic */ }
      if (active) timer = window.setTimeout(poll, 80);
    };
    void poll();
    return () => {
      active = false;
      clearTimeout(timer);
      setEnergy(0);
    };
  }, [listening]);

  return energy;
}
