# ferris-luanti for Go

A client for the [Luanti](https://www.luanti.org/) protocol, to write bots in
Go. It joins a server, and lets a program chat, walk, dig, place, use
inventories and answer forms, while reading what the server sends. It works
with Luanti servers from 5.10.0 on, and needs Go 1.27 or newer.

## Installing

The protocol is a Rust library, which this package runs as a helper program,
`ferris-luanti-ipc`. There are two things to get:

```sh
go get github.com/ApolloX939/ferris-luanti/go
```

and the helper **from the same release**: GitHub releases carry it for Windows
and Linux (x86_64). Put it on your `PATH`, or say where it is in
`Options.Helper`. For other systems, build it with Rust:

```sh
cargo install --git https://github.com/ApolloX939/ferris-luanti ferris-luanti-ipc
```

On Linux, mark a downloaded helper as a program first: `chmod +x`.

## Using

```go
import ferris "github.com/ApolloX939/ferris-luanti/go"

bot, err := ferris.Login(ctx, ferris.Options{
	Server:   "localhost:30000",
	Name:     "bot",
	Password: "password",
})
if err != nil {
	return err
}
defer bot.Close()

if err := bot.SendChat(ctx, "hello"); err != nil {
	return err
}
for event, err := range bot.Events(ctx) {
	if err != nil {
		return err
	}
	switch e := event.(type) {
	case ferris.Chat:
		fmt.Println(e.Message)
	case ferris.Died:
		err = bot.Respawn(ctx)
	}
}
```

[examples/bot](examples/bot/main.go) is a complete one.

## The model

- A `Client` is one bot with its own helper process. Its methods may be used
  from several goroutines.
- Every method takes a `context.Context`. Canceling it stops a walk or a
  command partway; anything else already sent is carried out all the same.
- A result that is a pointer is `nil` where there is nothing, such as a node in
  a block that is not loaded.
- Events wait until they are read, up to 100,000; beyond that the oldest are
  dropped, and `DroppedEvents` counts them. `IgnoreEvents` leaves kinds out.
- The player has gravity only while the program walks (`Walk`, `GoTo`,
  `WalkPath`).
- `Close` leaves the server and says how many chat messages were never sent.
  If your program ends without it, the helper leaves the server by itself.

## Failures

`errors.Is(err, ferris.ErrClosed)` and `ferris.ErrCanceled` tell those two
apart. `errors.As` gets a `*ferris.DeniedError` when the server refuses the
player, and a `*ferris.Error`, with the library's own error as JSON, for the
rest.

## Chat is limited, twice

The client paces chat as Luanti's own does: at first 5 messages at once,
building to 10, then 1.25 a second, with the rest waiting. The server has its
own limit, by default 8 messages in 10 seconds, and refuses what goes over it
with a message to the sender. To stay within that:

```go
Settings: ferris.Settings{
	Chat: &ferris.ChatLimits{Burst: new(float32(5)), PerSecond: new(float32(0.8))},
},
```

## Settings

`Options.Settings`, `Reconnect`, `Memory` (long-term memory in SQLite or
PostgreSQL) and `MediaCache` are all optional: what is left unset is the
library's default.

```go
Reconnect: &ferris.Reconnect{TimedOut: true, Shutdown: true},
Memory:    &ferris.MemorySettings{URL: "sqlite:memory.db", Name: "home"},
```

## Any request

Every method builds a request that `Request` also takes:

```go
answer, err := bot.Request(ctx, "Players") // json.RawMessage
```

The parts of a form (`Form.Formspec.Elements`) and the protocol messages the
library does not handle (the `Message` event) are given as JSON.

## Developing

```sh
cargo build -p ferris-luanti-ipc   # in the repository's root
go test ./...                      # in go/; the live tests are skipped
```

For the live tests, set `FERRIS_LUANTI_HELPER` to the built program, and
`FERRIS_LUANTI_TEST_SERVER` to the throwaway server of `docker/luanti-test`,
such as `127.0.0.1:30010`.

`testdata/` keeps Go and Rust in step. `samples.json` is written by the Rust
tests, and `requests.json` and `logins.json` by the Go tests; each side fails
when the other has changed. `FERRIS_LUANTI_UPDATE_SAMPLES=1` writes them anew:

```sh
FERRIS_LUANTI_UPDATE_SAMPLES=1 cargo test -p ferris-luanti-bindings samples
FERRIS_LUANTI_UPDATE_SAMPLES=1 go test ./...
```

Releasing is one GitHub release, tagged `v` and the version: the workflow adds
the `go/v...` tag that Go needs to see it.
