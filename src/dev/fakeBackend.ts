/**
 * DEV ONLY (VITE_FAKE_BACKEND=1): the IPC contract in the browser, so the UI can
 * be worked on and photographed without Rust or a model.
 *
 * Say something containing "fail" for an error, "slow" for a model that is
 * still loading. A link plays reading a page (with "broken" in it, a failed
 * one), "search" plays a search. `window.fake` triggers events by hand. `?scenario=empty` starts
 * with no data; `?proactive=off` stops the automatic proactive message.
 */
import { emit } from '@tauri-apps/api/event';
import { mockIPC, mockWindows } from '@tauri-apps/api/mocks';
import type {
  ChatTurn, Fact, Followup, GenSettings, InternetConfig, Note, PersonalitySettings, ProactivityConfig,
  WebStep,
} from '../types.ts';
import { personalityProblem } from '../lib/personality.ts';
import { searchUnfinished } from '../lib/web.ts';

const params = new URLSearchParams(location.search);
const empty = params.get('scenario') === 'empty';

const sleep = (ms: number) => new Promise(resolve => setTimeout(resolve, ms));
let nextId = 100;
const id = () => `fake-${++nextId}`;

/** A local time `days` from today. */
function at(days: number, hour: number, minute = 0): string {
  const d = new Date();
  d.setDate(d.getDate() + days);
  d.setHours(hour, minute, 0, 0);
  return d.toISOString();
}
const ago = (minutes: number) => new Date(Date.now() - minutes * 60_000).toISOString();

const turn = (role: ChatTurn['role'], content: string, created_at: string, stopped?: boolean): ChatTurn =>
  ({ id: id(), role, content, created_at, stopped });

let history: ChatTurn[] = empty ? [] : [
  turn('user', 'I have a job interview on Thursday at 10 and I am a bit nervous.', at(-1, 18, 2)),
  turn('assistant', 'That is completely normal. A little preparation usually helps a lot. Which part worries you most?', at(-1, 18, 2)),
  turn('user', 'Mostly the technical questions. Can you help me plan the evening before?', at(-1, 18, 5)),
  turn('assistant', `Here is a calm plan:

1. **Review** your two strongest projects (30 min)
2. **Practise** answering out loud (20 min)
3. Lay out clothes and check the route

| Time | What |
|---|---|
| 19:00 | Projects |
| 19:30 | Practice |

A useful habit for coding questions:

\`\`\`ts
// say your plan before you write it
function solve(input: string[]) {}
\`\`\`

The [STAR method](https://en.wikipedia.org/wiki/Situation,_task,_action,_result) helps for the other questions.`, at(-1, 18, 6)),
  turn('user', 'What is this about? https://en.wikipedia.org/wiki/Job_interview', at(-1, 18, 9)),
  {
    ...turn('assistant', 'It is an overview of job interviews: the common kinds, and how to prepare for them.', at(-1, 18, 9)),
    web: [{
      kind: 'page', target: 'https://en.wikipedia.org/wiki/Job_interview', status: 'done',
      title: 'Job interview - Wikipedia',
    }],
  },
  turn('proactive', 'Good morning! How did the preparation go? You have one more day.', ago(47)),
  turn('user', 'Pretty well. Remind me to call Ana at 17:30.', ago(45)),
  turn('assistant', 'Done. I will remind you at 17:30 to call Ana.', ago(45)),
];

let followups: Followup[] = empty ? [] : [
  { id: 'f1', kind: 'reminder', message: 'Call Ana', reason: 'You asked me to', fire_at: at(0, 17, 30), created_at: ago(45) },
  { id: 'f2', kind: 'check_in', message: 'How did the interview go?', reason: 'Interview on Thursday at 10', fire_at: at(1, 12, 30), created_at: ago(900) },
  { id: 'f3', kind: 'reminder', message: 'Renew the car insurance before it lapses', reason: 'You asked me to', fire_at: at(12, 9), created_at: ago(3000) },
];

let facts: Fact[] = empty ? [] : [
  { id: 'm1', text: 'Has a job interview on Thursday at 10:00.', category: 'plans', created_at: ago(1000) },
  { id: 'm2', text: 'Lives in Cluj and speaks English, Romanian and Russian.', category: 'about you', created_at: ago(20000) },
  { id: 'm3', text: 'Prefers short answers in the morning.', category: 'preferences', created_at: ago(40000) },
];

let notes: Note[] = empty ? [] : [
  {
    id: 'n1', started_at: at(-1, 18, 2), ended_at: at(-1, 18, 9), topic: 'Preparing for the job interview',
    summary: 'The user is nervous about the technical questions in the interview. The agent suggested a calm evening of going over two projects and practising out loud.',
    open: 'how the technical questions went', raised: 0, raised_at: null,
  },
  {
    id: 'n2', started_at: at(-6, 20, 15), ended_at: at(-6, 20, 40), topic: 'Whether to get a dog',
    summary: 'The user would love a dog but is away three days a week. The agent advised waiting until the new job is settled. The user decided to wait until spring.',
    open: null, raised: 1, raised_at: at(-4, 19, 30),
  },
];

let gen: GenSettings = { temperature: 0.7, top_p: 0.95, context_window_tokens: 8192, thinking: false, gpu_layers: null };
let proactivity: ProactivityConfig = {
  check_ins: true, max_check_ins_per_day: 3, quiet_start: '22:00', quiet_end: '08:00',
  desktop_notifications: true, keep_running_in_background: true,
  daily_hello: false, hello_time: '19:30',
};
let internet: InternetConfig = {
  read_links: false, search: false, search_service: 'wikipedia', searxng_url: '', tavily_key: '',
};
let personality: PersonalitySettings = {
  personality: 'assistant', agent_name: '', own_text: '',
  assistant_text: 'You are the user\'s personal assistant, warm and practical. Keep replies short.',
  friend_text: 'You are the user\'s friend, someone to talk with in the evening. You have opinions of your own.',
};
let voiceId = 'en_US-lessac-medium';
const voices = [
  ...['Anna', 'Maria', 'Victor'].map((label, i) => ({
    id: `supertonic-3-${i}`, label, about: i < 2 ? 'Woman' : 'Man', kind: 'natural',
    languages: ['English', 'Romanian', 'Russian'], installed: false, download_bytes: 398_646_995, needs_consent: true,
  })),
  { id: 'en_US-lessac-medium', label: 'Lessac', about: 'American accent', kind: 'simple', languages: ['English'], installed: true, download_bytes: 0, needs_consent: false },
  { id: 'en_GB-cori-medium', label: 'Cori', about: 'British accent', kind: 'simple', languages: ['English'], installed: false, download_bytes: 63_536_345, needs_consent: false },
];

async function downloadVoice(id: string) {
  const voice = voices.find(v => v.id === id)!;
  const total = voice.download_bytes;
  for (let part = 0; part <= 10 && total; part++) {
    await emit('download_progress', { filename: voice.label, downloaded: total * part / 10, total, done: part === 10, voice_id: id });
    await sleep(200);
  }
  for (const v of voices) {
    if (v.id === id) Object.assign(v, { installed: true, download_bytes: 0 });
    else if (v.kind === 'natural' && voice.kind === 'natural' && !v.installed) v.download_bytes = 292_000;
    if (v.kind === voice.kind) v.needs_consent = false;
  }
  return null;
}
let modelFile = '/home/you/models/Qwen3-8B-Q5_K_M.gguf';

let stopRequested = false;
let speechId = 0;

/** Plays what a message would look up, and says what to answer with. */
async function lookUp(message: string): Promise<{ steps: WebStep[]; text?: string }> {
  const link = message.match(/https?:\/\/\S+/)?.[0] ?? (/http/i.test(message) ? 'https://example.com/' : null);
  if (!link && !/search/i.test(message)) return { steps: [] };
  const step: WebStep = link
    ? { kind: 'page', target: link, status: 'running' }
    : { kind: 'search', target: 'rust newest version', status: 'running' };
  await emit('chat_web', [{ ...step }]);
  await sleep(1500);
  let text: string;
  if (link && /broken/i.test(link)) {
    Object.assign(step, { status: 'failed', error: 'The site did not answer.' });
    text = 'I could not open that page, so I do not know what it says. Could you paste the text here?';
  } else if (link) {
    Object.assign(step, { status: 'done', title: 'An example page about planning a calm week' });
    text = 'The page is about planning a calm week: a few fixed points, and room around them.';
  } else {
    step.status = 'done';
    step.results = [
      { title: 'Announcing the newest Rust release | Rust Blog', url: 'https://blog.rust-lang.org/' },
      { title: 'Releases · rust-lang/rust', url: 'https://github.com/rust-lang/rust/releases' },
      { title: 'Rust (programming language) - Wikipedia', url: 'https://en.wikipedia.org/wiki/Rust_(programming_language)' },
    ];
    text = 'According to the Rust blog, the newest release is listed at the top of its front page.';
  }
  await emit('chat_web', [{ ...step }]);
  return { steps: [step], text };
}

async function reply(message: string): Promise<ChatTurn> {
  stopRequested = false;
  const state = (s: string) => emit('chat_state', { state: s });
  const userTurn = turn('user', message, new Date().toISOString());

  if (/fail/i.test(message)) {
    await state('thinking');
    await sleep(900);
    await state('idle');
    throw 'The model server is not running. Open Models and start a model.';
  }
  history.push(userTurn);
  if (/slow/i.test(message)) {
    await state('waiting_for_model');
    await sleep(3500);
  }
  await state('thinking');
  const web = await lookUp(message);
  let content = '';
  for (const word of 'The user wrote to me. I should answer briefly, mention the reminder if it matters, and ask one question.'.split(' ')) {
    if (stopRequested) break;
    await sleep(90);
    await emit('chat_delta', { kind: 'reasoning', text: `${word} ` });
  }
  await state('writing');
  const text = web.text ?? `Sure. Here is what I suggest about “${message.slice(0, 40)}”:\n\n- take it **one step** at a time\n- tell me when it is done\n\nWould you like me to remind you later?`;
  for (const piece of text.match(/\S+\s*/g) ?? []) {
    if (stopRequested) break;
    await sleep(140);
    content += piece;
    await emit('chat_delta', { kind: 'content', text: piece });
  }
  const answer = turn('assistant', content, new Date().toISOString(), stopRequested || undefined);
  if (web.steps.length) answer.web = web.steps;
  history.push(answer);
  await state('idle');
  return answer;
}

/** Replies are serialised, as in the real backend. */
let queue: Promise<unknown> = Promise.resolve();

async function proactive(content = 'You asked me to remind you: call Ana.') {
  const message = turn('proactive', content, new Date().toISOString());
  history.push(message);
  await emit('proactive_message', message);
}

function handle(cmd: string, args: Record<string, unknown>): unknown {
  switch (cmd) {
    case 'get_history': return history.slice(-(args.limit as number));
    case 'send_message': {
      const result = queue.then(() => reply(args.message as string));
      queue = result.catch(() => {});
      return result;
    }
    case 'stop_generation': stopRequested = true; return null;
    case 'reset_chat': history = []; facts = []; notes = []; return null;

    case 'get_gen_settings': return { ...gen };
    case 'set_gen_settings': gen = args.settings as GenSettings; return null;
    case 'list_models': return [
      { filename: '/home/you/models/Qwen3-8B-Q5_K_M.gguf', quant_type: 'Q5_K_M', param_count: '8B', file_size_bytes: 5.9e9, last_modified: ago(10000) },
      { filename: '/home/you/models/gemma-4-12B-it-qat-q4_0.gguf', quant_type: 'Q4_0', param_count: '12B', file_size_bytes: 7.5e9, last_modified: ago(100) },
    ];
    case 'swap_model': modelFile = args.modelPath as string; return null;
    case 'clear_model': modelFile = ''; return null;

    case 'list_facts': return [...facts];
    case 'forget_fact': facts = facts.filter(f => f.id !== args.id); return null;
    case 'list_notes': return [...notes];
    case 'forget_note': notes = notes.filter(n => n.id !== args.id); return null;
    case 'get_memories': return facts.map(f => f.text);

    case 'list_followups': return [...followups];
    case 'cancel_followup':
    case 'fire_followup_now': {
      const found = followups.find(f => f.id === args.id);
      followups = followups.filter(f => f.id !== args.id);
      void emit('followups_changed');
      if (cmd === 'fire_followup_now' && found) void proactive(found.message);
      return null;
    }
    case 'get_proactivity_settings': return { ...proactivity };
    case 'set_proactivity_settings': proactivity = args.settings as ProactivityConfig; return null;
    case 'proactivity_ready':
      if (!empty && params.get('proactive') !== 'off' && !readySeen) setTimeout(() => void proactive(), 8000);
      readySeen = true;
      return null;
    case 'quit_app': throw 'The fake backend cannot quit. Close the browser tab.';

    case 'get_personality_settings': return { ...personality };
    case 'set_personality_settings': {
      const next = { ...personality, ...args.settings as Partial<PersonalitySettings> };
      const problem = personalityProblem(next, personality);
      if (problem) throw `Not possible: ${problem}`;
      personality = next;
      return null;
    }

    case 'get_internet_settings': return { ...internet };
    case 'set_internet_settings': {
      const next = args.settings as InternetConfig;
      const problem = searchUnfinished(next);
      if (problem) throw `Please ${problem}`;
      internet = next;
      return null;
    }
    case 'test_search': {
      const tried = args.settings as InternetConfig;
      if (/broken/i.test(tried.searxng_url)) throw 'The search server did not answer.';
      return ['Rust (programming language) - Wikipedia', 'Rust Programming Language', 'Rust Blog'];
    }

    case 'stop_speaking': return null;
    case 'begin_reply_speech': return ++speechId;
    case 'add_reply_speech':
    case 'speak_next': console.info('[fake] speak:', args.pieces); return null;
    case 'start_voice_input':
      setTimeout(() => void emit('voice_transcript', 'What do I have tomorrow?'), 4000);
      return null;
    case 'stop_voice_input': return null;
    case 'get_audio_energy': return 0.005 + Math.random() * 0.03;
    case 'list_curated_voices': return voices.map(v => ({ ...v }));
    case 'get_tts_voice': return voiceId;
    case 'set_tts_voice': voiceId = args.voiceId as string; return null;
    case 'download_curated_voice':
    case 'preview_voice': return downloadVoice(args.voiceId as string);
    case 'get_voice_license': return 'The license of the natural voices.\n'.repeat(60);
    case 'prepare_speech': return null;

    case 'get_setup_status': return {
      ready: true, chat_model: modelFile, embed_model_ready: true, stt_model_ready: true,
      stt_vocab_ready: true, stt_ready: true, data_dir: '/tmp/fake',
      binaries: { llama_ready: true, piper_ready: true, ort_ready: true, ort_note: '' },
    };
    case 'check_system_deps': return {
      platform: 'linux', vcredist_ok: true, vulkan_ok: true, llama_server_ok: true,
      llama_server_msg: 'llama-server (fake)', prerequisites: [],
    };
    case 'get_system_status': return {
      sidecars: {}, active_model: { filename: modelFile, quant_type: 'Q5_K_M', param_count: '8B', file_size_bytes: 0, last_modified: ago(0) },
      memory: { episodic_count: history.length, semantic_count: facts.length, last_write: ago(2), last_distillation: ago(30), last_embed_latency_ms: 21 },
      audio: { device_name: 'default', sample_rate: 16000, channels: 1, vad_state: 'Silent', energy_level: 0, last_stt_result: null, last_stt_latency_ms: 0, last_tts_latency_ms: 0, tts_buffer_fill_pct: 0 },
    };
    case 'get_debug_events': return [{ timestamp: ago(1), component: '[MONITOR]', message: 'llama online' }];
    case 'get_last_context': return null;
    case 'plugin:shell|open': window.open(args.path as string, '_blank', 'noopener'); return null;
    case 'plugin:dialog|open': return null;
    default: throw `unknown command ${cmd}`;
  }
}

let readySeen = false;

export function installFakeBackend() {
  mockWindows('main');
  mockIPC((cmd, args) => handle(cmd, (args ?? {}) as Record<string, unknown>), { shouldMockEvents: true });
  setInterval(() => void emit('sidecar_health', {
    name: 'llama', alive: !!modelFile, state: modelFile ? 'online' : 'offline', port: 18080, latency_ms: 3, status_code: 200,
  }), 2000);
  Object.assign(window, { fake: { proactive, emit } });
}
