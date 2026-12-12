# [Ferris Luanti](README.md) > Plan

Keep this file updated (mark things, e.g.: "- **done, 2026-11-30** The topic of nodes, liquids, entities, just an example" )

## Protocol

Based on 5.18, with support back to 5.10 (older servers will be denied by us)

Things we need to plan for:

- Async
- JSON compatible format (mostly for IPC)
- SQLite and/or PostgreSQL (for long-term memory/storage)
- Use the item and node definitions and media the server sends (for tool info and hazards, plus a later feature of screenshots and a connectable `ferris-luanti-client` that can see what the bot sees, as if the bot were a real player on a Luanti client)

### End-Goal

The library should give a program the ability to:

- Login or register an account
- Send and receive Chat (including issuing and parsing Chat commands)
- Track its inventory (and be able to craft, and answer mods' forms as a player would, this includes a long-term memory for inventories at a location)
- Interact and Punch Entities (Mineclonia will be hard, as there are hostile entities, the protocol should give a program everything it needs, it's up to the program to decide fighting or other ways to handle hazards)
- Reconnecting capabilities (reconnecting must not crash or shut down servers older than 5.18.0, so on those, hold `CLIENT_READY` until at least 1.5 s after login; a busy server may need longer)
- Interact and Dig Nodes/blocks in the world (along with a long-term memory of the world, the protocol should come with a pathfinder)

> Basically, the goal is a full-fledged protocol that allows a program to do **everything** a Luanti client and player can do (all in a program)

There will also be bindings for other programming languages:

- Python (by wheel(s))
- Go (by IPC)

## Decisions

- **Scope:** the library does what a Luanti client does, plus what the End-Goal lists. What a player knows or decides (how a mod's machine works, what attacks, what to build) is for the program
- **Crates**, split by job (names other than `-proto` and `-client` can still change):
  - `ferris-luanti-proto`: wire types and codecs, no I/O
  - `ferris-luanti-session`: session state, networking, world, pathfinder
  - `ferris-luanti-storage`: long-term memory
  - `ferris-luanti`: the crate programs depend on
  - `ferris-luanti-bindings`: what the bindings share
  - `ferris-luanti-python` and `ferris-luanti-ipc`: bindings
  - `ferris-luanti-client`: the viewer
- **Language:** English only. Support for other languages is separate from this roadmap
- **Newer servers:** servers newer than 5.18 are allowed, but expect undefined behavior (it might also work just fine)
- **License:** `MIT OR Apache-2.0`
- **First release:** waits until everything in the roadmap is done
- **Async runtime:** Tokio only
- **Storage:** SQLite and PostgreSQL, both from the start
- **Go IPC:** the Go program starts a helper process and exchanges JSON lines over stdio
- **JSON:** variants as serde names them by default; settings need only what differs from the default and refuse unknown names; times are seconds

## Roadmap

In the order to do it. "(from alternate source)" means the code or design is copied or adapted from there. "(partly from alternate source)" means some of it is new. Unmarked items are new work.

### 1. Foundation

- **done, 2026-11-30** Cargo workspace, lints and formatting rules (from alternate source)
- **done, 2026-11-30** Throwaway Luanti 5.18.0 test server in Docker, with a test mod (from alternate source)
- **done, 2026-11-30** CI and release workflow, with publishing off (from alternate source)

### 2. Wire protocol

- **done, 2026-11-30** Wire primitives, compound types and zstd (from alternate source)
- **done, 2026-11-30** Message codecs with round-trip, truncation and damaged-input tests (from alternate source)
- **done, 2026-11-30** Record of protocol facts, verified and unverified (from alternate source)
- **done, 2026-11-30** JSON representation of public types, so later steps get it as they go

### 3. Connect and join

- **done, 2026-11-30** UDP transport: reliability, channels and split packets (from alternate source)
- **done, 2026-11-30** Register and log in with SRP, checked against reference vectors (from alternate source)
- **done, 2026-11-30** Item and node definitions, media download and cache (from alternate source)
- **done, 2026-11-30** Join, leave, kicks and access denial (from alternate source)
- **done, 2026-11-30** `CLIENT_READY` hold for servers older than 5.18.0, before any repeated rejoin testing (from alternate source)
- **done, 2026-11-30** Reconnect policy: what to retry, how often, never after a ban (from alternate source)
- **done, 2026-11-30** Start the `ferris-luanti` facade: re-exports, prelude, guide and examples (from alternate source)

### 4. Chat

- **done, 2026-11-30** Send and receive chat, and issue chat commands (from alternate source)
- **done, 2026-11-30** Parse command replies into usable results
  - Replies are collected as text, with Luanti's own refusals recognized, and `/help` is walked for the list of commands

### 5. World and movement

- **done, 2026-11-30** Map blocks, nodes and node metadata (from alternate source)
- **done, 2026-11-30** Walking, gravity, collision, climbing and swimming (from alternate source)
- **done, 2026-11-30** Pathfinder (from alternate source)

### 6. Inventory and interaction

- **done, 2026-11-30** View and change inventories, including chests (from alternate source)
- **done, 2026-11-30** Dig, place and use, with tool timing (from alternate source)
- **done, 2026-11-30** Craft (from alternate source)

### 7. Formspecs

- **done, 2026-11-30** Parse, answer and send formspecs (from alternate source)

### 8. Entities and survival

- **done, 2026-11-30** Track objects and other players (from alternate source)
- **done, 2026-11-30** Punch and interact with entities, checked against a live server (partly from alternate source)
- **done, 2026-11-30** Health, breath, damage, death and respawn (partly from alternate source)
  - Breath is only unit-tested
- **done, 2026-11-30** Report hazards from node definitions
  - `hazard_at` reports damage and drowning, and the pathfinder keeps out of them by default. Contact damage that a mod deals from its own code does not show
- **done, 2026-11-30** Report fall damage to the server, as a player's client does

### 9. Long-term memory

- **done, 2026-11-30** Storage interface with SQLite and PostgreSQL backends
  - Kept per server name. A SQLite file serves one bot; a PostgreSQL database can be shared
- **done, 2026-11-30** Remember the world, and let the pathfinder use it
  - Map blocks with node names and when last seen. A changed block is written once every 15 seconds at most, and when the client forgets it or disconnects; blocks that did not change are noted as seen together
- **done, 2026-11-30** Remember inventories by location

### 10. Games

Check that the protocol works on each: join, move, dig, place and answer its forms. No helpers for a game or its mods.

- Check against Mineclonia
  - **done, 2026-12-07** On its test server (`docker/mineclonia-test`), a new player joins, walks, places cobble, digs it and collects it, answers a sign's form, and fills and empties a chest. The server needs LuaJIT turned off or it crashes
- Check against Skyblock: Zero
  - **done, 2026-12-07** On its test server (`docker/skyblock-test`), a new player punches the Core, places a bridge off it, walks it and digs it up, and answers the inventory form and the questbook
- Check against Minetest Game
  - **done, 2026-12-06** A test server with a generated world (`generated` in `docker/luanti-test`: Luanti's default map generator, a fixed seed, survival). On it, a path over hills is found and walked, the sea drowns and a path keeps out of it, lava in a cave burns and a path keeps out of it, a trunk, dirt and coal are dug with their tools and collected, and a way over hills that only long-term memory knows is found and walked

### 11. Older servers

- **done, 2026-12-07** Support 5.10.0 to 5.17.x (protocol 46 and later), including zlib data (from alternate source)
- **done, 2026-12-07** Refuse servers older than 5.10.0 (from alternate source)
  - Unit-tested only: no server that old is run
- **done, 2026-12-07** Test against real old servers, reconnecting included (partly from alternate source)
  - Every live test of the Luanti test servers, flat, survival and generated, passed on each release from 5.10.0 to 5.17.0 (`docker-compose.versions.yml`). The game checks are only run on 5.18.0

### 12. Bindings

- **done, 2026-12-07** Review the `ferris-luanti` facade's public API
  - A timed dig can be given up, the types that errors and methods carry can be named, and `Config`, `ChatLimits`, `ReplyTiming`, `CommandInfo` and `ActiveObject` can gain fields without breaking programs
- **done, 2026-12-07** JSON form for the session types, such as `Event` and `Config`
  - With the `serde` feature: settings, events, what a program reads (command replies, objects, the player) and the errors. The world and the session as a whole are left to the shared layer's snapshots
- **done, 2026-12-07** Shared layer for bindings: worker, events and snapshots as JSON (partly from alternate source)
  - `ferris-luanti-bindings`: a client on its own thread, one request type for what a program does and reads (forms, long-term memory and cached media included) and a queue of events that drops the oldest past 100,000. Forgotten blocks are only named unless the login asks for their contents
  - Walks and commands run beside other requests and can be canceled. A new walk replaces the one under way; a second command waits its turn
- **done, 2026-12-08** Python wheels (partly from alternate source)
  - The `ferris_luanti` package: a blocking `Client` and an asyncio `AsyncClient`, a method for each request, types, two example bots. CI tests it on Windows, macOS and Linux; a release attaches wheels for Windows and Linux x86_64, and uploads them to PyPI only if the repository turns that on
- **done, 2026-12-08** Go: helper process and Go package
  - `ferris-luanti-ipc`, one for each bot, and the Go package in `go/` (Go 1.27): a typed method for each request and typed events and answers, checked against what Rust writes and reads. The parts of a form and unhandled protocol messages stay JSON. A release attaches the helper for Windows and Linux x86_64 and adds the `go/v...` tag

### 13. Seeing what the bot sees

- **done, 2026-12-09** Screenshots from the bot's world data and media
  - `ferris-luanti-render` draws them on the CPU, as the `screenshot` feature of `ferris-luanti` and a `Screenshot` request in Python and Go (which need a `media_cache`). First or third person, the server's lighting or full, with or without the player's screen
  - Not drawn: particles; sun, moon, stars and clouds; shadows and other effects; the minimap; digging cracks; view bobbing and the hand's swing; rarer texture modifiers; textures that are not PNG; sprite-sheet and automatic-rotation animation. The server's field-of-view setting is ignored, and the crosshair does not change when it is on an object
- `ferris-luanti-client`: a connectable viewer
  - **done:** the window's layout; the link (the `viewer` feature of `ferris-luanti`, and `AcceptViewers` and `Activity` requests in Python and Go); the connection's state, the position, the chat and the bot's activity; the textures and models, fetched from the bot (which needs a media cache) and kept by the viewer; the 3D view, drawn on the graphics card, with the HUD and held item; third person; the Options tab (X-ray draws at full brightness, and is off at every start; the other options are remembered); the Inv tab (the inventory screen drawn as the server's form says, with a tooltip over each item); forms the bot has open, popped up over the view until closed as in Luanti or hidden by the person watching; the Armor tab (`3d_armor` and Mineclonia: the worn pieces beside the player's model) and the Ender tab (Mineclonia's ender chest and `void_chest`)
  - Not drawn in a form: animation (`animated_image` shows its first frame); pointed-at and pressed looks; `field[]` without a position; elements this library does not know
  - **done:** control, as below under Control

#### Viewer design

Watching is built first, and control later; the link between bot and viewer is designed for both from the start.

```
+-----------------------------------+------------------------+
|                                   | Inv | Armor | Ender |  |
|  View (1st person, or 3rd)        |   Options              |
|  HUD, hotbar, held item           |                        |
|  popup forms on top               |  selected tab          |
+-----------------------------------+                        |
|  x ...      y ...      z ...      |                        |
+-----------------------------------+------------------------+
|  Chat                             |  What the bot is doing |
+-----------------------------------+------------------------+
```

**Screen**

- View: first person by default, or third person. The HUD (the server's elements included), hotbar and held item are drawn in it, as a Luanti client does
- Forms pop up over the view (chests and furnaces too, with the player's slots in them). The player's own inventory screen is in its tab instead
- Show the connection's state (reconnecting, kicked, died), so that a still picture is not taken for an idle bot
- The right column can be collapsed, for the view to fill the window
- What the bot is doing is as the bot program reports it
- An icon shows whether the bot can be controlled at the moment

**Tabs**

- Inv: the inventory screen the server sends, with as many columns as it has
- Armor: only if the game or a mod has armor
- Ender or void chest: only if there is one. View only, unless such a chest is open. Tested 2026-12-09, for control: both send the chest's list to the client at all times; Mineclonia refuses a move in or out unless an ender chest is within reach (open or not), while `void_chest` allows it from anywhere
- Options: lighting as the server has it or full brightness everywhere; an X-ray mode, off by default (many servers ban it), leaving chosen nodes undrawn; connection settings: viewer to bot, and bot to Luanti server. The latter are read only, even for the viewer in control

Knowing about armor and ender chests belongs to the viewer, not to the library.

The view moves every frame, not only when the world is built again: the bot, its view and every object glide from where they are shown to where they are said to be: a step in about a tenth of a second, a turn longer the wider it is (a half turn about a third of a second). A jump of more than a few nodes shows at once.

**Bot and viewers**

- The bot process accepts viewers, so that a bot written in any of the languages can be watched
- Several viewers can watch one bot. One that joins gets the current state, then the changes; no history
- Closing a viewer does not end the bot, by default
- Accepts viewers from the same computer only by default, needs a token, and never sends them the server password
- Every link is encrypted: a Noise handshake keyed from the token, which so is never sent. Whoever hears a link can try tokens against it, so a token used beyond this computer should be long, as a made one is

**Control**

- One viewer at a time can have control; the others only watch
- A second viewer that asks while one has control is refused
- The bot program decides when there is control: it is off until the program allows it, and the program turns it off and on whenever and wherever it wants. Turning it off takes it from whoever has it, and it is free again once on. The viewer says how control stands, in fixed words. The library does not guess when the program is busy
- A bot can so be anything from watch-only to a client that keeps a player online while they are away, to be taken over when they want
- Control from another computer needs a token the library made, not one the program picked
- Control sends the same requests as the bindings
- Done: Python and Go allow control and ask what the bot points at (`AllowControl` and `Pointed`)
- Done: looking, walking and chat. A button takes control. Clicking the view captures the mouse, as in Luanti, and Esc gives it back; the person's own look shows at once. WASD, Space, Shift and E move, K, J and H switch flying, fast and noclip (used only with the privilege), and T or / opens the chat. Whoever has control can send server commands, with the bot's privileges
- Aiming, digging and placing work as in Luanti: the mouse buttons, wheel and number keys; an outline around what is aimed at, and the game's cracks on a node being dug. Players, mobs and dropped items can be punched and right-clicked as well as nodes
- Done: asking what the bot points at (`Session::pointed`, or `pointed_toward` for another look), by Luanti's rules
- Done: the mouse buttons, wheel and number keys, and the outline around what the bot points at, and cracks on a node being dug, the game's own if it sends the picture
- Forms and inventory work as in Luanti: all its mouse handling of items, crafting included, and every part of a form that takes input. While steering, I frees the mouse and shows the Inv tab, and I or Esc goes back
- Done: moving, dropping and crafting items, and closing a form with Esc, and working buttons, text fields, checkboxes, dropdowns, scrollbars, tabs, lists and tables. Not yet the wheel scrolling a scroll container, button keys or hypertext links; the split of a left drag shows only once the server answers
- Done: seeing and changing the keys in Options, kept with the other options; the mouse buttons and Esc are not changed there

### 14. First release

- Example bot: done, `cargo run -p ferris-luanti --example bot` (chat commands, follow, go to, dig, respawn, reconnect)
- API guide and crate documentation: done. `API.md` is the guide, the README is the front page, each crate has a map of its modules, and CI builds the docs with warnings denied (the Python and Go READMEs still say "not on PyPI yet" and need that changed when publishing)
- Fuzz the decoders: done. `ferris-luanti-fuzz` feeds each reader of outside bytes mangled and random input in `cargo test`; `fuzz/` holds the cargo-fuzz targets, which CI runs for 30 seconds each (first run on CI still to be seen)
- Before publishing, look again at the oldest Python the wheels support: done, it is 3.12 (3.11 stops getting security fixes in October 2027)
- Publish to crates.io and PyPI

## Separate From the Roadmap

Not planned as part of this project's roadmap, so the first release does not wait for it.

- Other languages: reading the server's translation files (`.tr`, `.po` and `.mo`, with plural forms)
