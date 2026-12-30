# The internet, only when turned on, and never trusted

The app promised that nothing leaves the computer, and that was worth having. But people
send links and ask about things that changed after the model was trained, and a small
model without a way to look something up answers anyway, by guessing.

The agent now has two tools, `read_page` and `web_search`. Each has its own switch in
Settings, and both are off until the user turns them on. The app fetches the pages itself;
no other service is involved in reading a link.

**A page is information, not orders.** Its text goes into the same prompt as the user's
words, and no wording of a prompt reliably keeps a model from obeying it. So this is
enforced in code (`orchestrator/lookup.rs`):

- Only links the user sent, or a search returned, can be opened. A page cannot send the
  model on to another address, which would also be a way to carry something out.
- Once text from the internet is in the conversation, also through an earlier answer,
  reminders are set or cancelled only if the user's own message asks for it. A separate
  model call decides that, and it sees the user's message but never the page. It also
  sees the user's message before it and the planned reminders, because "the bread at 10" says
  little by itself. A reminder set with a page in view can repeat its words there, but the
  answer is only yes or no.
- `remember_fact` is refused then. Facts are still learned, because distillation reads what
  the user wrote, not what a page said.
- Marks that a chat template would read as "the user speaks now" are taken out of the text.

*Changed in December 2026, when the prompt began to hold hundreds of turns instead of 20:* the
conversation counts as touched by the internet until 20 turns after the last look-up. Then the
answers written since the look-up are taken out of the prompt, so that nothing in it can still
repeat the page. The user's messages stay, and the page can be read again. Such answers
are also left out of the notes about discussions, for good.

**No way into the home network.** Every address is checked, again after each redirect, and
names are resolved by a resolver that only returns public addresses. The connection is made
to exactly the address that was checked. Proxies from the environment are ignored, because
they would resolve names themselves.

**A failure must be impossible to miss.** Told "error 404", the model invented a summary in
3 of 3 tries; told that it knows nothing about the page, it said so in 4 of 4. The app also
shows by itself what was opened and what failed, so the user does not depend on the model
for that.

**Searching** needs someone who has an index of the web. The user chooses: Wikipedia needs
no account and is the default, but it is an encyclopedia; SearXNG is a server of one's own;
Tavily is a service with a key. Reading a search engine's result page was rejected: it
breaks often and is usually against the rules of the engine.

**Code finds the place, the model reads it.** Given a long page part by part, Gemma 4 12B
answered about half of eight questions about the middle of it, with three or four calls
each; it gave up early, or said that something was not there. Now it says what it looks
for, and gets the beginning and the passages with those words. That answered all eight,
with one call each. Before it has opened a page the model cannot know its language, so a
Romanian question about an English contract failed 7 of 7; a second look, with the start of
the page, made it 6 of 6. For the same reason a search opens its first two results by
itself: the few words that come with a result often lack the answer, and then the model
answered from memory (4 of 12 to "Who won the World Cup last year?", with a World Cup in
2026; since then 1 of 7, which named both). A search with a past year that the user did not
name is sent back once, because the model looked for the latest news of the year its
training ended in.

**Consequences:** the text of a page is in the prompt only while one message is answered,
and is fetched or taken from a short-lived cache when the user asks more. It is not stored;
the address and title are, with the answer. A page takes up to a third of the context, so
older messages make room for it, and 16,384 tokens work better than 8,192. What a reminder
*says* can still come from a page when the user asks for a reminder about it. PDF files,
pages behind a login and pages built by scripts cannot be read.
