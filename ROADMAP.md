# Roadmap

Open items, in no fixed order. Nothing here is promised.

- Make it a friend to talk with: remember discussions, write first, sound warmer
  ([idea](docs/ideas/discussion-partner.md), [#2](https://github.com/vcostin/proactive-agent/issues/2)).
- Read links pasted in the chat, and search the web, both off until turned on
  ([idea](docs/ideas/internet.md), [#3](https://github.com/vcostin/proactive-agent/issues/3)).
- Verify Windows and macOS end to end; today CI only checks that they compile.
- Replace the archived Piper binary (options in [ARCHITECTURE.md](ARCHITECTURE.md) and,
  with newer models, in the [friend idea](docs/ideas/discussion-partner.md)).
- Improve speech-to-text decoding for words it commonly confuses (see
  [ADR 0001](docs/adr/0001-host-stt-ort-hard-cutover.md)).
- Generate the TypeScript types for commands from the Rust signatures.
- Signed releases and updates.
