# Tool calls instead of `<defer>` text

The model scheduled follow-ups by appending a `<defer>{…}</defer>` tag to its
reply, which was extracted with a regular expression. In tests on the Host the
follow-up could not be parsed, a request for 17:30 became "in 60 minutes" (the
model was never told the time), only one follow-up per reply was possible, only
whole minutes could be expressed, and the raw tag was streamed to the user.

The model now asks for follow-ups with native tool calls. It states the intent,
either a delay or a local wall-clock time; Rust validates the arguments and does
all date arithmetic, and reports errors back to the model so it can correct them.
Nothing the model writes is trusted to be well-formed. The current date and time
are part of the prompt.

**Consequences:** the chat model and server must support tool calling. Follow-up
text never appears in the visible reply. Other model servers can be added behind
`ModelAdapter` if they speak tool calls.
