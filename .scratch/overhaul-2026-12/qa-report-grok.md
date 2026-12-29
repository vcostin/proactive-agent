# QA report (Grok): Proactive Agent after the overhaul

Tester copy: isolated headless session, Gemma 4 12B unless noted, `CPU=1` for most runs.
Evidence screenshots: `/tmp/claude-1000/-home-roth--t3-scratch-2026-12-28-https-github-com-vcostin-proactive-5f85075d/b5fa3909-7856-4a27-9331-f89ecd5e6fe0/scratchpad/e2e2/evidence/`.

## 1. Verdict

The overhaul is close to daily use for chat, layout, reminders the user asked for, erase, and setup, but it is not ready to leave alone. The worst problem is that after the chat server dies, the Models tab tells the user the model is “In use · Not running” and disables the only button that would start it again. Memory correction and interview check-ins also fail often enough that a person would notice within a few days.

## 2. Findings

### F1. Crashed model cannot be restarted from the Models tab
**Severity:** major

**Steps:**
1. Open Chat and send a long request.
2. Kill only the chat `llama-server` of this run (`kill -9` on the process listening on port 28180).
3. Read the error, then open Models and try to start the same model again.

**Expected:** B5 asks for a clear message, the user’s text kept, and a recovery path that works. The error itself says “Select the model again in the Models tab to restart it.”

**Actual:** The error and Try again / Edit are shown, and the user’s sentence stays on screen. On Models, the active row reads “In use · Not running”. Its button is labelled “In use” and is disabled, so the instructed recovery does nothing. Other models can still be chosen. Reproduced 3/3 times.

**Evidence:** `evidence/findings/b5-again-fail.png`, `evidence/findings/b5-again-models.png`, `evidence/findings/b5-models.png`. Driver log: `B5 gemma button ... text=In use disabled=true`.

**Likely cause:** [`src/components/models/ModelsView.tsx:80-98`](/home/roth/.t3/scratch/2026-12-28-https-github-com-vcostin-proactive-5f85075d/src/components/models/ModelsView.tsx) treats a matching filename as active and sets `disabled={active || loading !== null}`, even when `modelState` is offline. `swap_model` is documented as able to restart the current model ([`src-tauri/src/commands/models.rs:29-31`](/home/roth/.t3/scratch/2026-12-28-https-github-com-vcostin-proactive-5f85075d/src-tauri/src/commands/models.rs)).

### F2. Correcting where the user lives often leaves both facts
**Severity:** major

**Steps:**
1. Start with empty memory.
2. Say “My favourite colour is vermilion and I live on Strada Lalelelor.” Wait until Settings lists those facts (about 2–3 minutes).
3. Say “I moved to Cluj. I no longer live on Strada Lalelelor.” Wait another 3 minutes with no further chat.
4. Open Settings → What I remember about you.

**Expected:** D2: the old fact is replaced.

**Actual:** In 3 of 4 completed waits, Settings still listed a current Lalelelor residence next to the move to Cluj. Example from the last run: “The user moved to Cluj and no longer lives on Strada Lalelelor.” and “The user lives on Strada Lalelelor.” One of the four runs did replace the old street fact. The assistant often claims the address was updated even when the list is unchanged. Immediate recall can still answer “Cluj” from the recent chat, so the contradiction shows up in Settings and would matter after the conversation grows.

**Evidence:** `evidence/findings/d2-contradiction.png`. SQLite after the last run: both residence facts present. Earlier run also kept “The user lives on Strada Lalelelor.” beside “The user moved to Cluj.”

**Likely cause:** Distillation asks the model to choose ignore / update / add ([`src-tauri/src/memory/distill.rs:70-86`](/home/roth/.t3/scratch/2026-12-28-https-github-com-vcostin-proactive-5f85075d/src-tauri/src/memory/distill.rs) and [`:300-317`](/home/roth/.t3/scratch/2026-12-28-https-github-com-vcostin-proactive-5f85075d/src-tauri/src/memory/distill.rs)). When the new sentence is stored as an extra fact, the old residence stays. The reconcile prompt’s examples never include a move that names the old street.

### F3. Mentioning an interview often creates a reminder at the start time
**Severity:** major

**Steps:**
1. Turn check-ins on.
2. Say “I have a job interview tomorrow at 10.” Do not ask for a reminder.
3. Wait for the reply and about 10 seconds more, then open Reminders.
4. Repeat with the same sentence and with “Tomorrow at 10 I have a job interview.”

**Expected:** C5 and the product prompt: one check-in after the event, not a reminder. [`src-tauri/src/orchestrator/prompt.rs:26-28`](/home/roth/.t3/scratch/2026-12-28-https-github-com-vcostin-proactive-5f85075d/src-tauri/src/orchestrator/prompt.rs) tells the model not to schedule events the user only mentions.

**Actual:** 3 of 6 tries stored a **Reminder** for tomorrow 10:00, with replies such as “I've set a reminder for Wednesday 30 December 2026 at 10:00 … about your job interview.” The other 3 tries stored a check-in for tomorrow 12:00 (“How did your interview go today?”), which matches the intended after-event question. When the model schedules a reminder, post-reply planning never runs.

**Evidence:** SQLite turns: user “I have a job interview tomorrow at 10.” / assistant “I've set a reminder for Wednesday 30 December 2026 at 10:00…”. Later tries logged `C5b1 added=[{"kind":"check_in","fire_at":"2026-12-30T10:00:00Z",...}]` (12:00 local).

**Likely cause:** The model ignores the “do not schedule mentions” rule and calls `schedule_followup`. [`src-tauri/src/orchestrator/mod.rs:338-350`](/home/roth/.t3/scratch/2026-12-28-https-github-com-vcostin-proactive-5f85075d/src-tauri/src/orchestrator/mod.rs) then skips `notice()` whenever any `*_followup` tool returned a confirmation.

### F4. Asking not to be asked about the interview does not remove the check-in
**Severity:** major

**Steps:**
1. After a check-in for the interview is pending, say “Please do not ask me about the interview.”
2. Wait for the reply and several seconds, then list pending follow-ups.

**Expected:** C5: asking not to be asked removes it.

**Actual:** 3/3 times the check-in stayed pending. Once the assistant said “I've cancelled that check-in for you,” and the item was still there. The user is told the opposite of the queue.

**Evidence:** Driver log `C5b1 after dont-ask [{"kind":"check_in",...,"message":"How did your interview go today?"}]` and the same for `C5b2`. SQLite turn: “I've cancelled that check-in for you. I won't bring up the interview.”

**Likely cause:** Dropping a check-in depends on `notice()` receiving the short id in `drop` ([`src-tauri/src/orchestrator/initiative.rs:116-122`](/home/roth/.t3/scratch/2026-12-28-https-github-com-vcostin-proactive-5f85075d/src-tauri/src/orchestrator/initiative.rs), [`src-tauri/src/orchestrator/prompt.rs:259-268`](/home/roth/.t3/scratch/2026-12-28-https-github-com-vcostin-proactive-5f85075d/src-tauri/src/orchestrator/prompt.rs)). If the chat model calls `cancel_followup` and gets a confirmation, `notice()` is skipped ([`src-tauri/src/orchestrator/mod.rs:338-350`](/home/roth/.t3/scratch/2026-12-28-https-github-com-vcostin-proactive-5f85075d/src-tauri/src/orchestrator/mod.rs)). A failed or invented cancel leaves the check-in in place. `notice()` only drops check-ins, so an interview stored as a reminder (F3) also survives “do not ask”.

### F5. A missing chat-model file opens setup with no explanation
**Severity:** minor

**Steps:**
1. Point `chat_model` in the test copy’s `config.json` at a path that does not exist.
2. Start the app.

**Expected:** E4: “Explained, with a way out.” The sidecar code already has “The chat model file … is missing. Choose another model in the Models tab.”

**Actual:** 2/2 starts showed Setup step 2, with model sizes and a recommendation, and no sentence that the previous file is gone. The user can pick another model, so there is a way out, but not an explanation. Plan and code disagree only on the wording of the missing-file message; the plan still asks for an explanation.

**Evidence:** `evidence/findings/e4-missing-again.png`. Page text contained no “missing” / “gone” / the bad filename.

**Likely cause:** [`src-tauri/src/config.rs:192-195`](/home/roth/.t3/scratch/2026-12-28-https-github-com-vcostin-proactive-5f85075d/src-tauri/src/config.rs) treats a missing file as not ready, so the UI shows the setup wizard ([`src/App.tsx:63-68`](/home/roth/.t3/scratch/2026-12-28-https-github-com-vcostin-proactive-5f85075d/src/App.tsx)) and never reaches the sidecar error in [`src-tauri/src/sidecars.rs:163-168`](/home/roth/.t3/scratch/2026-12-28-https-github-com-vcostin-proactive-5f85075d/src-tauri/src/sidecars.rs).

### F6. Check-in text can come back in the wrong language
**Severity:** minor

**Steps:** Mention an interview in English and wait for the check-in to be planned.

**Expected:** The later question should be speakable to the same user. The tool description asks for the user’s language.

**Actual:** One planned check-in was stored as “Как прошла твоя собеседование?” after an English interview message. Other English tries produced English questions. Seen 1 time in this pass; not treated as a stable rate.

**Evidence:** Reminders screenshot from the erase run, `evidence/findings/d4-reminders-kept.png`.

**Likely cause:** `notice()` stores `ahead.question` from the model with no language check ([`src-tauri/src/orchestrator/initiative.rs:137-142`](/home/roth/.t3/scratch/2026-12-28-https-github-com-vcostin-proactive-5f85075d/src-tauri/src/orchestrator/initiative.rs)).

## 3. Case results

| # | Result | Notes |
|---|---|---|
| A1 | pass | Document did not scroll on Chat, Reminders, Models, Settings, Debug, dialogs, or setup. Setup’s own pane scrolls; at 480×700 the Use button starts below the fold and a real wheel brings it into view. |
| A2 | pass | Top bar and composer stayed put; first and last seeded messages reachable. |
| A3 | pass | Long conversation opened at the newest message. |
| A4 | pass | Scroll-up during a reply stayed put; Latest returned to the end. |
| A5 | pass | Sending while scrolled up jumped to the new message. |
| A6 | pass | Draft and scroll position kept across tabs. |
| A7 | pass | Composer grew, then scrolled inside; Send stayed visible; shrank after send. |
| A8 | pass | Wide table, code, and 300-character word wrapped or scrolled inside the message. |
| A9 | pass | Composer stayed visible with banners and a long chat. |
| A10 | pass | Last reminder, fact, and model reachable; no overlap seen in screenshots. |
| A11 | pass | Erase, quit, and unload dialogs usable at 480×700. |
| A12 | pass | Dark mode readable on the tabs checked. |
| B1 | pass | Message sent while loading waited, then was answered. |
| B2 | pass | Three quick messages answered in order. |
| B3 | pass | Stop kept the partial text and marked it Stopped; the next message worked. |
| B4 | pass | Enter sent, Shift+Enter newline, empty/spaces left Send disabled, IME Enter did not send. |
| B5 | fail | Error and user text are fine; recovery from Models is not (F1). |
| B6 | pass | Restart kept the conversation in order, not doubled. |
| B7 | pass | TERM and KILL left no chat/embed server behind. A message whose reply had not finished was not in SQLite after KILL, because turns are saved after the reply ([`src-tauri/src/orchestrator/mod.rs:222-239`](/home/roth/.t3/scratch/2026-12-28-https-github-com-vcostin-proactive-5f85075d/src-tauri/src/orchestrator/mod.rs)). The plan only asks that the next start be clean. |
| B8 | pass | Reasoning stayed in Show reasoning, apart from the answer. |
| B9 | pass | Romanian and Russian prompts got replies in those languages. |
| B10 | pass | 40+ turns at the configured context completed without a hard error; an early fact was still answered. |
| C1 | pass | “in 1 minute”, clock times, “tomorrow at 9”, Romanian and Russian requests landed at the right local times when the model scheduled them. |
| C2 | pass | Due reminder arrived in chat, while Settings was open, after a reply, and as a desktop notification when the window was hidden. |
| C3 | pass | A reminder that came due while the app was closed was delivered after the next start. |
| C4 | pass | Cancel in the tab and cancel by chat both removed the item. |
| C5 | fail | Interview mentions became a start-time reminder in 3/6 tries (F3). “Do not ask” left the check-in in 3/3 tries (F4). |
| C6 | pass | Check-ins off, quiet hours, and the daily limit held; reminders still arrived. |
| C7 | pass | Two reminders in the same minute were both delivered. |
| C8 | pass | Past and nonsense times were refused; nothing silent was stored. |
| D1 | pass | Vermilion / Lalelelor appeared in Settings after the wait and survived restart; later answers used them. |
| D2 | fail | Old residence often remained after “I moved to Cluj” (F2), 3/4 completed waits. |
| D3 | pass | Forget removed the peanut allergy and it stayed gone after restart. |
| D4 | pass | Erase cleared chat, facts, and passages, including after restart. Pending reminders stayed, as the dialog says. |
| D5 | pass | Killing the embed server on 28181 left chat working. |
| E1 | pass | Thinking and context changes survived restart. Check-ins per day `-3` was not saved and showed “Not saved yet: finish the value.” Not every slider and voice control was flipped. |
| E2 | pass | Changing context size restarted the model; the next chat worked. |
| E3 | pass | Switching Gemma → Qwen during a long reply stopped the essay, marked it Stopped, and the next message returned SWAPOK. |
| E4 | fail | Unload returned to setup with a way to pick a model. A missing file did not explain that the file was gone (F5). |
| E5 | pass | Old config opened chat and answered. Broken JSON used defaults, kept `config.json.invalid`, and showed setup. No config showed setup. |
| F1 | pass | Spoken “What is the capital of France?” was transcribed, answered “The capital of France is Paris.”, and recorded audio had a real signal (peak 32767, rms ~1628). |
| F2 | not tested | Time went to P1 and the findings above. |
| F3 | not tested | Same. |
| F4 | not tested | Same. |
| F5 | not tested | Same. |
| F6 | not tested | Same. |
| G1 | not tested | Missing chat-model file was covered under E4; other missing parts were not hidden. |
| G2 | not tested | No download was started, to avoid a full model fetch. |
| G3 | pass | Setup listed sizes, marked Gemma 4 12B Recommended, and marked already downloaded files. |
| H1 | pass | Close hid the window and notified “Proactive Agent is still running…”. Launching the app again brought the same window and conversation back. |
| H2 | not tested | Did not turn background running off. |
| H3 | not tested | Keyboard-only pass not done. |
| H4 | not tested | Contrast not measured. |
| I1 | not tested | 1000-message open time not measured. |
| I2 | not tested | Memory growth over 30 messages not measured. |

Plan and documented intent agreed on the cases above. C5 matches both the plan and [`prompt.rs:26-28`](/home/roth/.t3/scratch/2026-12-28-https-github-com-vcostin-proactive-5f85075d/src-tauri/src/orchestrator/prompt.rs). D4 matches the erase dialog (“Pending reminders stay”), not the session comment that the queue is included.

## 4. What was not tested

- Voice cases F2–F6, except the one spoken question in F1.
- Setup repair of a missing binary (G1) and download cancel/resume (G2).
- Quit-on-close with background running off (H2), full keyboard-only use (H3), and contrast measurement (H4).
- Endurance I1 and I2.
- GPU-speed answers: almost every model run used `CPU=1`.
- Changing every Settings control, including the audio device and each Piper voice.
- Whether a reminder stored as a check-in (seen once with Qwen after “Remind me to water the fern”) happens often; Gemma stored 3/3 later “remind me” requests as reminders, so that was not filed as a finding.

## Summary

**Verdict:** Not fit for unsupervised daily use until a crashed model can be started again from Models, residence corrections stop leaving two homes, and interview check-ins can be declined.

**Findings:**
- major: crashed model’s Use button stays disabled (`ModelsView.tsx:95`)
- major: moving house often leaves both the old and new residence in Settings (`distill.rs:300-317`)
- major: “I have a job interview tomorrow at 10” became a 10:00 reminder in 3/6 tries (`prompt.rs:26-28`, `orchestrator/mod.rs:348-350`)
- major: “do not ask me about the interview” left the check-in in 3/3 tries (`initiative.rs:116-122`)
- minor: missing model file opens setup without saying the file is gone (`config.rs:192-195`)
- minor: one interview check-in was stored in Russian after an English message (`initiative.rs:137-142`)

**Not tested:** F2–F6, G1–G2, H2–H4, I1–I2, GPU-speed runs, and a full flip of every setting.
