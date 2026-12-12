# [Ferris Luanti](README.md) > API

A guided tour of the library: what you import, what you call and what you get back. For every item, run `cargo doc --open -p ferris-luanti --all-features`. This page is the way in.

- [Crates](#crates)
- [Quick start](#quick-start)
- [Client](#client)
- [Config](#config)
- [Events](#events)
- [Session: state you can read](#session-state-you-can-read)
- [World and objects](#world-and-objects)
- [Walking and paths](#walking-and-paths)
- [Digging, placing, punching](#digging-placing-punching)
- [Inventories](#inventories)
- [Formspecs](#formspecs)
- [Chat and commands](#chat-and-commands)
- [Errors](#errors)
- [The protocol layer](#the-protocol-layer)
- [Pictures, memory and viewers](#pictures-memory-and-viewers)
- [Other languages](#other-languages)
- [Examples](#examples)
- [Lower levels](#lower-levels)
- [Being a good guest](#being-a-good-guest)

## Crates

| Crate | What it is |
|---|---|
| `ferris-luanti` | The facade. Depend on this one: it re-exports the rest and has a `prelude`. |
| `ferris-luanti-proto` | The protocol: wire types, messages, map blocks, definitions, formspecs, inventories. No I/O. It is `ferris_luanti::proto`. |
| `ferris-luanti-session` | The client: the join handshake as a state machine without I/O, a UDP driver on tokio, the world, physics, path finding. |
| `ferris-luanti-storage` | Long-term memory of the world and inventories, in SQLite or PostgreSQL (feature `storage`). |
| `ferris-luanti-render` | Pictures of what a client sees, drawn on the processor (feature `screenshot`). |
| `ferris-luanti-bindings`, `ferris-luanti-ipc` | What the Python and Go packages share: a client driven by JSON requests. |
| `ferris-luanti-client` | A window that shows what a bot sees and can take over from it (the viewer program). |

Features of `ferris-luanti`, all off by default:

| Feature | Adds |
|---|---|
| `serde` | `Serialize` and `Deserialize` for the data types, such as `Config`, `Event` and the errors. |
| `storage` | `ferris_luanti::storage`. |
| `screenshot` | `ferris_luanti::screenshot`. |
| `viewer` | `ferris_luanti::viewer`, so that a viewer can watch the bot. |

Everything a server sends is untrusted. Malformed data returns a typed error, and the decoders are fuzzed: they do not panic on it.

```rust
use ferris_luanti::prelude::*;
```

The prelude brings in `Client`, `ClientError`, `Config`, `Event`, `Session`, `World`, `ActiveObject`, `WalkInput`, `PathOptions`, `Form`, `Formspec`, `Submission`, `Inventory`, `ItemStack`, `InventoryAction`, `ChatKind`, `PointedThing`, `V3s16`, `V3f` and the error types, among others.

## Quick start

```rust,no_run
use ferris_luanti::prelude::*;

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut bot = Client::login("127.0.0.1:30000", "ferris", "secret").await?;
    bot.send_chat("hello, I am a bot").await?;

    while let Some(event) = bot.next_event().await? {
        match event {
            Event::Chat { message, .. } => println!("{}", unescape_enriched(&message)),
            Event::HealthChanged { hp, .. } => println!("hp {hp}"),
            _ => {}
        }
    }
    Ok(())
}
```

The model: **call actions on the `Client`, read what happened from `next_event`, read the state from `bot.session()`.** `next_event` also drives the connection (acknowledgements, resends, position reports, pending digs), so keep calling it, or `tokio::select!` it against your own timers.

## Client

A `Client` is a connection to one server. `Client::login` uses SRP, and registers the account if it does not exist (see `AuthIntent`).

| Method | Description |
|---|---|
| `Client::login(server, name, password)` | Connect, log in and wait until the join is complete. |
| `Client::connect(server, config, auth)` | Connect with your own `Config` and `AuthProvider` (`SrpLogin::new(password)` is the usual one). Does not wait for the join. |
| `wait_ready()` | Read events until `Event::Ready`. A refusal is `ClientError::Denied`. |
| `next_event()` | Run the connection until the next `Event`. `Ok(None)` means nothing more is coming. Cancel-safe. |
| `session()` | The state: map, inventory, position, definitions. |
| `disconnect()` | Leave. The `Departure` says how many chat lines never went out. |
| `set_reconnect(policy, auth)` | Come back by itself, see below. |
| `set_observer(f)`, `set_watcher(w)` | Be told of every event and every server message, for a copy of the state (what the viewer uses). |

Actions are `async` and return when the packet is handed to the socket: the server's answer arrives as an `Event`. `set_position`, `set_look`, `set_view_range`, `set_held_keys`, `walk` and `find_path` change local state and are not `async`.

### Reconnecting

Off unless you ask. Turn on the flags of a `Reconnect` and give the client a way to make a fresh `AuthProvider`, before reading events so that the first join is covered:

```rust,ignore
let mut policy = Reconnect::default();
policy.timed_out = true;
policy.kicked = true;
bot.set_reconnect(policy, || SrpLogin::new("secret"));
```

Each try is announced by `Event::Reconnecting`, and then the join events come again with a fresh session. Bans, a wrong password, a bad name, a wrong version and protocol errors are never retried. When it gives up, the last failure is returned as the error.

## Config

`Config::new(player_name)` gives the defaults. Fields are public: set what you need. `Config` may gain fields, so you do not build it with `Config { .. }`.

| Field | Default | Meaning |
|---|---|---|
| `player_name` | (required) | The name to join as. |
| `language` | empty | Language code sent to the server. |
| `intent` | `LoginOrRegister` | Or `LoginOnly`, `RegisterOnly`. |
| `join_timeout` | 30 s | Give up if the join makes no progress for this long. `None` waits forever. |
| `media_cache` | none | Where to look for announced media before asking for it, and where to keep what arrives. See `media_cache`. |
| `remote_media` | on | Fetch media from the server's remote HTTP servers first. |
| `media` | `All` | `All`, `None` or `Only(names)`. A bot that draws nothing can use `None`. |
| `deliver_media` | off | Whether `Event::MediaReceived` carries the file's contents. |
| `validate_definitions` | off | Parse every definition when it arrives, and fail the join on a bad one. |
| `chat` | `ChatLimits` | Outgoing chat pacing: `burst`, `per_second`, `max_queue`. |
| `track_map` | on | Keep the map, objects and player list. Off, blocks are only acknowledged. |
| `block_margin` | `Some(2)` | Blocks beyond the view range kept before they are forgotten. |
| `view_range` | 4 | Blocks around the player to ask for. Memory is about 16 KB a block, growing with the cube of the range. |
| `formspec_version` | | The newest formspec version the client says it can read. |

With the `serde` feature a `Config` is read from JSON: only what differs from the default is needed, and a name it does not know is refused.

## Events

`Client::next_event` returns an `Event`. State changes are already applied to the session when you see the event. `Event` is `#[non_exhaustive]`: end a `match` with `_ => {}`.

**Joining**

| Event | Meaning |
|---|---|
| `Authenticated { map_seed, .. }` | Login succeeded. |
| `Denied { reason, custom_reason, reconnect }` | The server refused. |
| `Reconnecting { cause, attempt, attempts, delay }` | The connection ended and the client will try again. |
| `ItemDefinitions { count }`, `NodeDefinitions { count }` | Definitions arrived. |
| `MediaAnnounced { .. }`, `MediaReceived { name, data, source, .. }`, `MediaRejected { name }` | Media. `data` is `Some` only with `deliver_media`. A file that does not match its announced SHA-1 is rejected. |
| `Ready` | The join is complete. |

**The world** (with `track_map`)

| Event | Meaning |
|---|---|
| `BlockReceived { pos }` | A map block arrived. May repeat for a position. |
| `NodeChanged { pos, node }` | A node changed. A removal gives the air node. |
| `NodeMetadataChanged { pos }` | A node's metadata arrived, changed or went. |
| `BlocksForgotten { blocks }` | Far blocks were dropped (`block_margin`); they come with the event. |
| `ObjectAdded`, `ObjectRemoved`, `ObjectMoved`, `ObjectChanged` `{ id }` | A player, mob or item came, went, moved or changed. Moves are frequent on a busy server. |
| `PlayerListChanged` | Players joined or left. |
| `DigFinishSent { pos }` | A `dig` has run its course and the finish was sent. |

**The player**

| Event | Meaning |
|---|---|
| `Moved { position, pitch, yaw }` | The server moved the player: teleport, respawn, correction. |
| `InventoryChanged`, `DetachedInventoryChanged { name }`, `HotbarSizeChanged { slots }` | Inventories. |
| `HealthChanged { hp, damage_effect }`, `BreathChanged { breath }`, `Died`, `PrivilegesChanged` | Vitals and privileges. |

**Chat and menus**

| Event | Meaning |
|---|---|
| `Chat { kind, sender, message, timestamp }` | A line of chat, or a command's answer. Ordinary chat has an empty `sender` and `<name> text` as the message. `unescape_enriched` removes color escapes. |
| `ShowFormspec { formname, formspec }` | The server shows a form. An empty `formspec` asks to close it. |
| `InventoryFormspecChanged` | A new form for the inventory screen. |
| `Disconnecting` | The server is ending the connection. |
| `Message(ToClient)` | A server message the session does not handle. |

## Session: state you can read

`bot.session()` is a `Session`. It is free of I/O, and `Client` is its glue to a socket. Most programs only read from it.

| Method | Description |
|---|---|
| `state()`, `error()` | Where the join is, and why it failed. |
| `player()` | The local player: `position()` (feet, in nodes; `None` until the server places the player), `pitch()`, `yaw()`, `hp()`, `breath()`, `privileges()`, `has_privilege(name)` and more. |
| `world()` | The map, objects and player list. |
| `inventory()`, `wielded_item()`, `hotbar_size()` | The player's inventory. |
| `detached_inventory(name)`, `inventory_at(&location)` | A mod's inventories, or any one by location. |
| `item_defs()`, `node_defs()`, `node_name(content)`, `node_features(content)` | What the server defined. |
| `reach()`, `eye_height()`, `in_reach(pos)`, `dig_params(pos)` | What the wielded item can reach and dig. |
| `pointed()`, `pointed_toward(pitch, yaw)` | What the player's look falls on. |
| `hazard_at(pos)` | Nodes that hurt, which the path finder keeps out of. |
| `time_of_day(now)`, `day_night_ratio(now)`, `lighting()`, `hud()` | What the server sets for the sky, light and screen. |
| `open_form(formspec)`, `shown_form()`, `node_formspec(pos)`, `inventory_formspec()` | Forms. |
| `queued_chat()` | Chat lines waiting for their turn. |

Positions are in **nodes** everywhere. A node at integer coordinates is centered on them, so a player standing on the node at `y = 0` is at about `y = 0.5`. Yaw is in degrees as Luanti measures it: 0 faces +z and 90 faces -x.

## World and objects

`session.world()` returns a `World`.

| Method | Description |
|---|---|
| `node(p)` | The node at a position, or `None` if its block is not loaded. |
| `neighbors(p)` | The six neighbors. |
| `is_loaded(p)` | Whether the block holding `p` is loaded. |
| `metadata(p)` | A node's metadata: its fields and inventory. |
| `block(pos)`, `blocks()`, `block_count()` | Map blocks by block position (16 nodes a side). |
| `object(id)`, `objects()`, `player_object(name)` | Objects in range. |
| `players()` | The names on the server's player list. |

A `Node` is `{ content, param1, param2 }`. Look the name up with `Session::node_name(node.content)`. An `ActiveObject` has `id`, `name`, `is_player`, `position`, `velocity`, `acceleration`, `rotation`, `hp`, `properties`, `attachment` and more. The library does not move an object between updates; extrapolate from `velocity` if you need to. Ids are reused after an object is removed.

## Walking and paths

`Client::walk(WalkInput, dt)` runs a model of Luanti's client physics (gravity, collision, jumping, sneaking, swimming, climbing, flying, slippery and bouncy nodes) for `dt` seconds. It needs the node definitions and the map around the player: nodes in unloaded blocks are solid.

| Field of `WalkInput` | Meaning |
|---|---|
| `heading` | Direction in degrees: 0 is toward +z, 90 toward -x. |
| `speed` | 0 (stand still) to 1 (walking speed). |
| `jump`, `sneak` | Jump; sneak (slow, no falling off edges). |
| `aux1`, `fast_move` | The fast key, and fast movement on (the `fast` privilege). Aux1 is the key a player holds to run. |
| `free_move`, `noclip` | Flying, and noclip (the `fly` and `noclip` privileges). |
| `autojump` | Jump by itself when walking into something a jump clears. |
| `aux1_descends`, `always_fly_fast`, `pitch_move`, `pitch` | The client settings of the same names. |

`WalkInput` may gain fields: start from `WalkInput::default()` and assign. A player attached to another object is carried by it, and `walk` does no physics (`Session::is_attached`). `Session::would_fall(input)` says whether the player would fall if it walked.

To go somewhere:

```rust,ignore
// find a way and walk it, waiting at most a minute
bot.go_to(goal, &PathOptions::default(), Duration::from_secs(60)).await?;

// or in two steps, to look at the path first
let path = bot.find_path(goal, &PathOptions::default())?;
bot.walk_path(path, Duration::from_secs(60)).await?;
```

While they walk, they read events too, and hold them for the next `next_event`. `PathOptions` has `max_visited`, `max_drop`, `body_height`, `diagonals`, `avoid_liquid` and `avoid_hazards`, and `with_` methods. It searches the loaded map with A*. A walk that makes no progress ends with `ActionError::Stuck`. `PathError` says `NoPosition`, `GoalNotStandable`, `NoPath` or `TooFar`.

## Digging, placing, punching

```rust,ignore
let params = bot.dig(V3s16 { x: 10, y: 5, z: -3 }).await?;   // DigParams { diggable, time, wear, .. }
// keep calling next_event: it sends the finish on time, then
// Event::DigFinishSent, and Event::NodeChanged if the server agreed
```

- `dig` checks that the wielded tool (or hand) can dig the node and that it is in reach, and returns as soon as the dig has started. The server limits how many dig times a player can bank, so many instant digs in a row can be refused. No event says so: the absence of `NodeChanged` is the answer.
- `place(under, above)` places the wielded item against `under`; `above` is the empty node in front of the pointed face. `place_sneaking` and `use_item_sneaking` do the same with the sneak key held.
- `punch(id)` punches an object, `interact_object(id)` right-clicks it, `use_item(pointed)` uses the wielded item, `activate()` is the "activate" key.
- `punch_node(pos)` and `right_click(pos)` first turn toward a node. `look_at(target)` only turns, and `client::actions::look_at(eye, target)` gives the pitch and yaw.
- `wield_item("default:pick_steel")` selects a hotbar slot holding the item, moving a stack there if it has to.
- `interact(action, pointed)` is the general form. `InteractAction` is `StartDigging`, `StopDigging`, `DiggingCompleted`, `Place`, `Use` or `Activate`. `PointedThing` is `Nothing`, `Node { under, above }` or `Object(id)`.
- `respawn()` after `Event::Died`.
- Reach is the server's limit: `Session::reach()` plus a little slack, measured from the eyes. `Session::in_reach(pos)` checks.

Where to stand, and in what order to do things, is for your program to decide.

## Inventories

`session.inventory()` is an `Inventory` of named `InventoryList`s (`main`, `craft`, `hand`, ...). A list has `name`, `width` and `items`, a vector of `ItemStack`s (`name`, `count`, `wear`, `metadata`; `ItemStack::parse` reads Luanti's item strings).

A mod's **detached inventories** (which forms call `detached:name`) are in `Session::detached_inventory(name)`. `Session::inventory_at(&InventoryLocation)` finds any inventory by location: `CurrentPlayer`, `Player(name)`, `NodeMeta(pos)` or `Detached(name)`.

`move_items(count, from_list, from_index, to_list, to_index)`, `drop_items` and `craft` cover the player's own inventory. For a chest or a furnace, build an `InventoryAction` with `InventoryLocation::NodeMeta(pos)` and give it to `inventory_action`. The server decides whether it happens, and answers with `Event::InventoryChanged`. To craft, put the ingredients in the `craft` list with `move_items`, then call `craft`.

## Formspecs

Formspecs parse offline, so a form can be examined and answered in plain code:

```rust
use ferris_luanti::proto::formspec::{Form, Formspec};

let spec = Formspec::parse("field[name;Your name;Alice]button_exit[1,1;2,1;ok;OK]");
let mut form = Form::new(spec);
form.set_text("name", "Bob");
let answer = form.press("ok").expect("there is such a button");
assert_eq!(answer.fields["name"], "Bob");
assert!(answer.quits());
```

- **Show:** `Event::ShowFormspec { formname, formspec }`. Open it with `session.open_form(&formspec)`, which applies the server's prepend unless the form says `no_prepend[]`.
- **Inspect:** `Form::formspec()` is the typed `Formspec`: its header settings and an `Element` tree. Elements Luanti does not know, or that are badly written, are `Element::Other`. `Formspec::layout()` gives each element its place in slot units.
- **Type and choose:** `set_text` types into a field. `set_checked`, `select_item`, `select_tab`, `set_scroll` and `select_row` return the answer Luanti sends at that moment. **Send it:** a checkbox, tab header, table or text list is in no other answer.
- **Answer:** `press(button)`, `enter(field)`, `close()` and `submit()` carry the fields along with the button. `Submission::quits()` says whether the form is closing.
- **Send:** `Client::send_form_fields(formname, &answer)`. **Use the `formname` the server showed**, or it will not accept it. A node's own form has `node_formspec(pos)` and `send_node_fields`.

## Chat and commands

- `send_chat(text)` sends one line. A line that starts with `/` is a command. Sending is paced by `Config::chat` as Luanti's own client paces it, so a line may wait its turn; `Session::queued_chat` says how many wait.
- `send_command("status", "")` sends `/status` and leaves the answer to come as an `Event::Chat`.
- `run_command(command, args, ReplyTiming::default())` sends a command and gathers its reply: it waits until the reply has been quiet for a while. Other events that arrive meanwhile are kept for `next_event`.
- `list_commands(timing)` reads the server's `/help` form into a list of `CommandInfo`.

## Errors

| Type | Where |
|---|---|
| `ClientError` | everything on `Client`; it holds the others |
| `SessionError` | the handshake and malformed payloads |
| `ChatError` | chat |
| `InteractError` | interaction, inventory, forms |
| `DigError` | digging |
| `WalkError`, `PathError`, `ActionError` | walking, path finding, going somewhere |
| `HelpError` | listing commands |
| `TransportError` | the socket |

They are `#[non_exhaustive]`, implement `std::error::Error` and `Display`, and the `Client` ones convert into `ClientError` with `?`. Actions return `NotJoined` before `Event::Ready` and `NoPosition` until the server has placed the player.

## The protocol layer

`ferris_luanti::proto` is free of I/O and works on byte slices.

| Module | Contents |
|---|---|
| `wire` | `V3f`, `V3s16`, and the readers and writers for the wire types. |
| `message` | `ToServer` and `ToClient`: every command, encoded and decoded. |
| `content` | Item and node definitions, read when asked for. |
| `map` | `Node`, `MapBlock` and block coordinates. |
| `nodemeta`, `nodebox` | A node's metadata; the boxes that make its shape. |
| `object` | Properties, animations, attachments and commands of active objects. |
| `inventory` | `ItemStack`, `InventoryList`, `Inventory`, `InventoryAction`. |
| `formspec` | The parser, `Form` and `Submission`. |
| `hud` | What the server puts on the screen. |
| `dig` | How long a node takes to dig, and tool reach. |
| `text` | `unescape_enriched`, and translation markup. |
| `compress`, `transport` | Compression, and packet framing, reliability and splitting. |

The facts the library relies on, with where each came from in Luanti's source, are in [PROTOCOL.md](PROTOCOL.md).

## Pictures, memory and viewers

**A picture** of what the bot sees, made by the processor (feature `screenshot`):

```rust,ignore
let mut media = Media::default();           // collects files from Event::MediaReceived
// ... media.note(&event) for each event, with Config::deliver_media on ...
let png = screenshot::take(&bot, &mut |name| media.get(name), &Options::default())?;
```

It can look from the eyes or from behind. See `ferris_luanti::screenshot`.

**Long-term memory** (feature `storage`): `storage::recorder::Recorder` writes the map and inventories to SQLite or PostgreSQL as they arrive, and `storage::memory::Memory` reads them back. Every record belongs to a named server, so two servers' worlds never mix. A SQLite file serves one bot at a time; a PostgreSQL database may be shared.

**A viewer** (feature `viewer`) lets a person watch the bot, and take over from it when the bot allows:

```rust,ignore
let viewers = Viewers::listen(Options::default())?;
viewers.watch(&mut bot);
println!("watch at {} with {}", viewers.address(), viewers.token());
viewers.activity("Looking for trees");
```

Then start `ferris-luanti-viewer` and give it the address and the token. The link is encrypted and needs the token; no viewer is ever sent the server password. The bot decides how much control a viewer may have.

## Other languages

The same client is driven from Python and Go, by JSON requests to a worker thread or a helper program. See the [Python README](crates/ferris-luanti-python/README.md) and the [Go README](go/README.md). The requests, and what a program gets back, are in the docs of `ferris-luanti-bindings`, and of `ferris-luanti-ipc` for the line protocol.

## Examples

| File | Shows |
|---|---|
| [hello.rs](crates/ferris-luanti/examples/hello.rs) | Log in, say hello, print the chat. |
| [explore.rs](crates/ferris-luanti/examples/explore.rs) | Print what the bot can see. |
| [bot.rs](crates/ferris-luanti/examples/bot.rs) | A complete bot: answers `!` commands in chat, follows a player, walks to a place, digs, respawns and reconnects. `cargo run --release -p ferris-luanti --example bot -- host:port Name --owner You` |
| [chat.rs](crates/ferris-luanti-session/examples/chat.rs), [map.rs](crates/ferris-luanti-session/examples/map.rs), [join_timing.rs](crates/ferris-luanti-session/examples/join_timing.rs) | Chat and commands, reading the map, timing each stage of a join. |

The Python examples are in [crates/ferris-luanti-python/examples](crates/ferris-luanti-python/examples), and the Go bot is [go/examples/bot](go/examples/bot/main.go).

## Lower levels

Public, but most programs do not need them.

- `ferris_luanti::session`: `Session` and what it uses, `AuthProvider` (implement it for your own login), and the sans-I/O calls `handle_payload(bytes, now)`, `poll_send()`, `poll_event()`, `next_timeout()` and `handle_timeout(now)`.
- `ferris_luanti::srp`: `SrpLogin` and the SRP primitives.
- `ferris_luanti::net`: `UdpTransport`, the tokio socket.
- `ferris_luanti::transport`: `Connection` and the reliable, ordered and split layers, as a state machine without I/O.
- `ferris_luanti::media_cache`: the `MediaCache` trait, a memory cache and a folder keyed by SHA-1, for `Config::media_cache`.
- `ferris_luanti::physics` and `ferris_luanti::path`: the stepper and the A* search, if you want them without a `Session`.

## Being a good guest

A bot is a player, and its chat is read by people. Do not connect to a server you do not run without the owner's say-so, keep chat within the server's limits, and use the throwaway server in [docker/luanti-test](docker/luanti-test/README.md) to try things.
