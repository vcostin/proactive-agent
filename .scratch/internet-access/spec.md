# Internet access: read links and search the web

Status: ready-for-human
GitHub issue: #3

## Goal

Paste a link and talk about it, or ask about something recent and let the assistant look it
up. The app promised that everything stays on the computer, so nothing changes until the
user turns this on.

## Rules

1. Two switches, both off: "Read links I paste" and "Search the web".
2. Nothing the app knows about the user is sent. The model writes the search words, and
   they are shown.
3. A page is information, not orders. This is enforced in code, not only asked for.
4. No way into the home network.
5. A page that could not be read is said to be unread. Nothing is made up.
6. What was opened, searched and failed is shown with the answer.

## Decided (the questions of issue #3)

| Question | Decision |
|--|--|
| Which search? | The user chooses. Wikipedia needs nothing and is the default, SearXNG is an own server, Tavily needs a key |
| Ask before opening a link? | No. With the switch on, a link the user sent is opened when the message needs it |
| Remember pages? | The text for 30 minutes, in memory only. The address and title stay with the answer |

How it is built: `ARCHITECTURE.md`, "The internet". Why: `docs/adr/0004-internet-only-when-turned-on.md`.
What was tested: `qa-report.md`.

## Not part of this

PDF files, pages behind a login, pages built by scripts, pictures, a browser that clicks,
looking something up before a reminder or check-in.
