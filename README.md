# Ferris Luanti

<img src="ferris-luanti-logo.svg" alt="A crab sending a block over a connection" width="200">

[![CI](https://github.com/ApolloX939/ferris-luanti/actions/workflows/ci.yml/badge.svg?branch=master)](https://github.com/ApolloX939/ferris-luanti/actions/workflows/ci.yml)
[![Crates.io](https://img.shields.io/crates/v/ferris-luanti)](https://crates.io/crates/ferris-luanti)
[![PyPI](https://img.shields.io/pypi/v/ferris-luanti)](https://pypi.org/project/ferris-luanti/)
[![Go Reference](https://pkg.go.dev/badge/github.com/ApolloX939/ferris-luanti/go.svg)](https://pkg.go.dev/github.com/ApolloX939/ferris-luanti/go)

[Ferris][1] joins the server: a [Luanti][2] client protocol library in [Rust][1], with packages for Python and Go.

It joins a Luanti server as a player and lets a program chat, run commands, walk, dig, place, use inventories and answer forms, while reading what the server sends: the map, other players, objects and inventories. It works with servers from 5.10.0 on, and is tested against 5.18.0.

It is a library for the protocol. It brings no bot behavior of its own: what a bot does is up to your program.

[1]: https://www.rust-lang.org/
[2]: https://www.luanti.org/

## Rust

```sh
cargo add ferris-luanti
```

```rust
use ferris_luanti::prelude::*;

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut bot = Client::login("127.0.0.1:30000", "ferris", "secret").await?;
    bot.send_chat("hello, I am a bot").await?;

    while let Some(event) = bot.next_event().await? {
        if let Event::Chat { message, .. } = event {
            println!("{}", unescape_enriched(&message));
        }
    }
    Ok(())
}
```

Call actions on the client, read what happens from `next_event`, and read the state from `bot.session()`. The [API guide](API.md) is a tour of the rest, and `cargo doc --open` has every item.

| Feature | Adds |
|---|---|
| `serde` | `Serialize` and `Deserialize` for the data types |
| `storage` | Long-term memory of the map and inventories, in SQLite or PostgreSQL |
| `screenshot` | A PNG of what the client sees, drawn without a graphics card |
| `viewer` | Letting a person watch the bot in a window, and take over from it |

## Python

```sh
pip install ferris-luanti
```

```python
import ferris_luanti

with ferris_luanti.Client.login("localhost:30000", "bot", "password") as bot:
    bot.send_chat("hello")
    for event in bot.events():
        if event.kind == "Chat":
            print(event.message)
```

Python 3.12 or newer. See the [Python README](crates/ferris-luanti-python/README.md) and its `examples`.

## Go

```sh
go get github.com/ApolloX939/ferris-luanti/go
```

The Go package runs a helper program, `ferris-luanti-ipc`, which comes from the same release. See the [Go README](go/README.md).

## The viewer

`ferris-luanti-client` is a window (its program is `ferris-luanti-viewer`) that shows what a bot sees: the world, the HUD, the chat, forms and inventories, with the bot's own activity beside it. The bot decides whether the viewer may only watch or may take over and play. The bot program accepts viewers with `ferris_luanti::viewer` (the `viewer` feature) and tells you the address and the token to give the viewer. It is the same from Python and Go.

## Trying things

[docker/luanti-test](docker/luanti-test/README.md) starts throwaway Luanti servers for testing. Do not point a bot at a server you do not run without the owner's say-so, and keep chat within its limits: a bot is a player, and people read what it says.

## What is in here

| Crate | What it is |
|---|---|
| [ferris-luanti](crates/ferris-luanti) | The facade: depend on this one |
| [ferris-luanti-proto](crates/ferris-luanti-proto) | Wire types, messages, map blocks, definitions, formspecs; no I/O |
| [ferris-luanti-session](crates/ferris-luanti-session) | The client, the world, physics and path finding |
| [ferris-luanti-storage](crates/ferris-luanti-storage) | Long-term memory |
| [ferris-luanti-render](crates/ferris-luanti-render) | Pictures drawn on the processor |
| [ferris-luanti-client](crates/ferris-luanti-client) | The viewer window |
| [ferris-luanti-bindings](crates/ferris-luanti-bindings), [ferris-luanti-ipc](crates/ferris-luanti-ipc), [ferris-luanti-python](crates/ferris-luanti-python), [go](go) | The Python and Go packages |

[PROTOCOL.md](PROTOCOL.md) records the protocol facts the library relies on, with where each came from in Luanti's source. [PLAN.md](PLAN.md) is the roadmap. Every reader of bytes from outside is fuzzed: see [fuzz](fuzz/README.md).

## License

Licensed under either of [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in this project by you, as defined in the Apache-2.0 license, shall be dual licensed as above, without any additional terms or conditions.
