# QA report: internet access

Tested on 29 December 2026 on Linux, debug build, Gemma 4 12B (Q4_0), context 8,192 unless
another size is named, with thinking on (as in the settings of the user) and off.

## Verdict

Fit for use. Reading links was right in every try of the last round. Searching is right most
of the time, but the model is small and can still mix what it finds with what it remembers,
so check what matters against the pages shown with the answer.

## How it was tested

- **The real app** in a hidden session with its own settings and data, on a copy of a real
  conversation database and on an empty one, with real pages and a real SearXNG server.
  Messages were typed and sent by script, not with a real keyboard.
- **The model**: `chat_eval` runs the real agent against invented pages and results, so the
  model cannot know the answers.
- **The code**: unit tests, and two reviews by another model (Grok 4.7), the first of the
  code, the second of the running app.

## Found and fixed on the way

| Problem | How often | Now |
|--|--|--|
| Asked for the most recent Formula 1 champion, it searched for 2025 and reported that winner as the latest | first try in the app | A search with a past year that the user did not name goes back to the model once, with today's date. Right in the app since, 2 of 2. In the eval 15 of 16 tries; once it insisted on the old year before it tried the new one |
| "Who won the FIFA World Cup last year?" (there was none in 2025, and one in 2026): it called 2022 the latest, from memory, although it had searched | 4 of 12 | A search also opens the first two results and brings what they say. 1 of 7: that answer named 2022 as the latest and then 2026 as well |
| With thinking on, asked to read a link and to set a reminder, it said that the reminder was set, and it was not | 3 of 10 | What it looked up comes with a note that the user also asked for this. 12 of 12 right |
| Questions about the middle of a long page: gave up early, said it was not there, or announced to read on and stopped | about half of 8 | The app finds the passages. 8 of 8, with one reading instead of three or four |
| The same with a page in another language than the question | 7 of 7 | 6 of 6 right |
| The text of a tool call was shown to the user when the rounds were used up | 3 of 10 search cases | Not seen again |
| What a server said about a failure reached the prompt uncleaned, and a failed attempt did not guard the reminders in the same reply | by review | Fixed, with tests that fail without the fix |
| Check-ins were planned with later answers in view, which can repeat a page | by review | Fixed, with a test that fails without the fix |
| A part of a page that does not exist was shown as read | by review | Shown as failed |

## Results

| What | Result |
|--|--|
| Rust tests, front-end tests, type check | 261 and 47 passed, no errors |
| `chat_eval`, 17 cases about the internet | thinking on: 34 of 34. Off: 33 of 34, the miss is the search for an old year above |
| `chat_eval`, older cases | 61 of 68. The misses are cases that score the same on `master`: "changed job", "preference" and "time in the past" (0, 0 and 1 of 6 on both) and "uses a fact" (10 of 12 on both) |
| Both switches off | No visit. It says that it cannot open links and names the setting |
| Links: Rust blog, Wikipedia in English and Romanian, the Rust book, a Romanian news site | Right, in the language of the question |
| Link with "remind me in 2 hours", then "cancel it" | Read, answered, the reminder is there, and gone afterwards |
| 35 cases tried by Grok, before the last three fixes above: news, documentation, GitHub, Romanian, Russian, two links at once, a link without `https://`, follow-up questions, failing links, settings, narrow window | All right except the World Cup question above. Facts were checked against the pages |
| Local addresses, a page built by scripts | Refused or failed with the reason, nothing made up |
| Search with SearXNG and with Wikipedia | Kernel and Blender version, Eurovision, Formula 1, Nobel Peace Prize, president of Romania, Bitcoin: right. The World Cup: see above |
| SearXNG without `json`, not running, wrong address | A message that says what to do |
| Stop during a search | Ends at once |
| Restart | What was opened and searched is still shown |

## Speed and graphics memory

| Context | Graphics memory used by the app |
|--|--|
| 8,192 | 8.0 GB |
| 16,384 | 8.1 GB |

A question about a long page took 11 to 21 s with thinking on at 16,384 tokens, from sending
to the end of the answer.

## Not covered

- **Tavily** was only tried with a wrong key, which it refuses as expected. Nobody searched
  with a real one.
- Windows and macOS, a real keyboard, and answers read aloud.
- PDF files, pages behind a login and pages built by scripts cannot be read, by design.

## Known limits

- The assistant can still give an old answer to a question about something recent.
- A site that refuses programs, such as blender.org, is shown as failed. The answer then rests
  on the few words that came with the result.
- When a search is stopped before the first word of the answer, the search words disappear
  from the chat with the empty reply.
- A page that is asked about as a whole and does not fit is summed up from its first part.
  The assistant says so.
