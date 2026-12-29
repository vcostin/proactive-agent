/** Reads one reply aloud while it is being written. */
import { api } from '../ipc.ts';
import { SpeechCutter, type SpeechPiece } from '../lib/speech.ts';

export class SpokenReply {
  #cutter = new SpeechCutter();
  /** The number the backend gave this reply. Asked for with the first piece. */
  #id: number | undefined;
  /** Calls go out one after the other: two at once could arrive in the wrong order. */
  #calls: Promise<void> = Promise.resolve();
  #begun = false;
  /** No more text is expected. */
  #over = false;
  #abandoned = false;

  constructor(private onError: (error: unknown) => void) {}

  /** Something was sent to be spoken. */
  get begun() {
    return this.#begun;
  }

  add(delta: string) {
    if (!this.#over) this.#say(this.#cutter.push(delta), false);
  }

  /** The reply is complete, and this is all of it. */
  finish(text: string) {
    if (this.#over) return;
    this.#say(this.#cutter.finish(text), true);
    this.#over = true;
  }

  /** Nothing more is sent. What the backend already has must be stopped there. */
  abandon() {
    this.#over = true;
    this.#abandoned = true;
  }

  #say(pieces: SpeechPiece[], last: boolean) {
    if (!pieces.length && !(last && this.#begun)) return;
    this.#begun = true;
    this.#calls = this.#calls.then(async () => {
      if (this.#abandoned) return;
      this.#id ??= await api.beginReplySpeech();
      if (!this.#abandoned) await api.addReplySpeech(this.#id, pieces, last);
    }).catch(e => {
      if (this.#abandoned) return;
      this.abandon(); // told once, not for each sentence
      this.onError(e);
    });
  }
}
