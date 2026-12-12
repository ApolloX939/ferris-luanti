# ferris-luanti for Python

A client for the [Luanti](https://www.luanti.org/) protocol, to write bots in
Python. It joins a server, and lets a script chat, walk, dig, place, use
inventories and answer forms, while reading what the server sends. It works
with Luanti servers from 5.10.0 on, and needs Python 3.12 or newer.

```sh
pip install ferris-luanti
```

There are wheels for Windows and Linux (x86_64). They are also attached to each
release on GitHub. Elsewhere, build it as below.

```python
import ferris_luanti

with ferris_luanti.Client.login("localhost:30000", "bot", "password") as bot:
    bot.send_chat("hello")
    for event in bot.events():
        if event.kind == "Chat":
            print(event.message)
```

`examples/` has two complete bots: `bot.py`, and `async_bot.py`, which walks in
one task while it listens in another.

## The model

- **Call actions, read events, read the state.** `bot.send_chat(...)` and
  `bot.dig(...)` act, `bot.next_event(timeout)` waits for what happens, and
  `bot.position()`, `bot.node((x, y, z))`, `bot.objects()` and
  `bot.inventory()` read what is known.
- **Positions** are `(x, y, z)`. Answers with more in them are dictionaries,
  copied, with positions as `{"x": .., "y": .., "z": ..}`, which every method
  takes too.
- **Events** have a `kind`, such as `"Chat"`, `"HealthChanged"` or
  `"ObjectAdded"`, and their details as attributes. Leave busy kinds out with
  `bot.ignore_events(["ObjectMoved"])`; the state is kept up to date anyway.
- **Each client has its own thread,** which keeps the connection up and queues
  events whether or not you are looking. Past 100,000 waiting events the oldest
  are dropped and counted in `bot.dropped_events`.
- **Errors** are `ferris_luanti.Error`, with `.error` to match on. `Denied` is
  a refused login, `Closed` a connection that has ended and `Canceled` a
  request that was given up.
- **Only what you give is sent.** A setting you leave out has the library's
  default; for one, all of the server's media is downloaded unless you pass
  `media="None"`.

## Chat is limited, twice

The client paces itself as Luanti's own client does: 5 chat messages or commands
at first, building up to 10 at once, then 1.25 a second. The rest wait their
turn. Leaving does not wait for them: `bot.close()` says how many were never
sent. A `with` block closes without telling you, so wait first if the last words
matter:

```python
bot.send_chat("bye")
while bot.status()["queued_chat"]:
    bot.next_event(0.1)
```

The server has its own limit, 8 messages per 10 seconds by default, which is
lower. It refuses what goes over, and says so in chat to the sender. A bot that
talks much should stay within it:

```python
ferris_luanti.Client.login(server, name, password, chat={"burst": 5, "per_second": 0.8})
```

## Walking and other long requests

`go_to`, `walk_path`, `run_command` and `list_commands` take a while, and the
other methods can be called meanwhile, from other threads or tasks.

- Ctrl+C during one gives it up.
- `bot.start(request)` returns an id at once, and the answer comes as a
  `"RequestDone"` event; `bot.cancel(id)` gives it up.
- A new walk replaces the one under way. A second command waits for the first.

With `asyncio`, `AsyncClient` has the same methods as coroutines, and canceling
a task gives its walk or command up:

```python
async with await ferris_luanti.AsyncClient.login(server, name, password) as bot:
    walk = asyncio.create_task(bot.go_to((10, 8, -4), limit=60))
    async for event in bot.events():
        if event.kind == "HealthChanged":
            walk.cancel()
```

## Long-term memory

```python
bot = ferris_luanti.Client.login(
    server, name, password,
    memory={"url": "sqlite:bot.db", "name": "my server"},
)
bot.find_remembered_items("default:diamond")
```

## The raw form

Every method builds a request that `bot.request(...)` also takes, such as
`bot.request("Players")` or `bot.request({"SendChat": {"text": "hi"}})`.

## Building

With Rust and Python 3.12 or newer, in a virtual environment:

```sh
pip install maturin pytest
maturin develop           # builds and installs into the environment
pytest                    # live tests are skipped without a server
maturin build --release   # a wheel, in ../../target/wheels
```

One wheel works with every Python from 3.12 on. `stubs.py` writes the types of
`AsyncClient`; run it after changing a method. For the live tests, set
`FERRIS_LUANTI_TEST_SERVER` to the throwaway server of `docker/luanti-test`,
such as `127.0.0.1:30010`.
