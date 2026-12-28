import type { AudioState as Audio } from '../../types.ts';
import { Row } from './Row.tsx';

export function AudioState({ audio }: { audio: Audio }) {
  return (
    <>
      <Row label="device" value={audio.device_name || '—'} />
      <Row label="sample rate" value={audio.sample_rate ? `${audio.sample_rate} Hz` : '—'} />
      <Row label="channels" value={audio.channels ? String(audio.channels) : '—'} />
      <Row label="VAD" value={audio.vad_state.toLowerCase()} />
      <Row label="energy" value={audio.energy_level.toFixed(3)} />
      <Row label="last STT" value={audio.last_stt_result ?? '—'} />
      <Row label="STT latency" value={`${audio.last_stt_latency_ms} ms`} warn={audio.last_stt_latency_ms > 2000} />
      <Row label="TTS latency" value={`${audio.last_tts_latency_ms} ms`} warn={audio.last_tts_latency_ms > 2000} />
      <Row label="TTS buffer" value={`${audio.tts_buffer_fill_pct.toFixed(0)}%`} />
    </>
  );
}
