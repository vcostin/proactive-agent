# SQLite instead of LanceDB for memory and history

Memory was stored in LanceDB, and the chat history shown in the UI was a separate
copy in the browser's `localStorage`. The model forgot the conversation on restart
while the UI still showed it, message ids collided with saved history, and
distillation could not reliably ask for "the turns after the last one I read".

We store chat history, facts and their embeddings in one SQLite file, and search
embeddings by exact cosine similarity in Rust. A personal assistant holds
thousands of rows, not millions: exact search is instant at that size, so a vector
database buys nothing. SQLite makes ordering, updates and deduplication ordinary
queries, and removes a heavy dependency and its `protoc` build requirement.

**Consequences:** history has one source of truth; there is no `localStorage`
copy. Search cost grows linearly with the number of rows, which is the thing to
revisit if the store ever reaches hundreds of thousands. Data in an old LanceDB
directory is not read.
