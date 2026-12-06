# [Ferris Luanti](README.md) > Plan

Keep this file updated (mark things, e.g.: "- **done, 2026-11-30** The topic of nodes, liquids, entities, just an example" )

## Protocol

Based on 5.18, with support back to 5.10 (older servers will be denied by us)

Things we need to plan for:

- Async
- JSON compatible format (mostly for IPC)
- SQLite and/or PostgreSQL (for long-term memory/storage)
- Use the item and node definitions and media the server sends (for tool info and hazards, plus a later feature of screenshots and a connectable `ferris-luanti-client` that can see what the bot sees, as if the bot were a real player on a Luanti client)
- Learn what the server doesn't send: recipes (from in-game crafting guides, where present) and which entities are hostile (by observation)

### End-Goal

The library should give a program the ability to:

- Login or register an account
- Send and receive Chat (including issuing and parsing Chat commands)
- Track its inventory (and be able to craft, and use things like 3d_armor, and QoL mods like unified_inventory_plus, this includes a long-term memory for inventories at a location)
- Interact and Punch Entities (Mineclonia will be hard, as there are hostile entities, the protocol should give a program everything it needs, it's up to the program to decide fighting or other ways to handle hazards)
- Reconnecting capabilities (reconnecting must not crash or shut down servers older than 5.18.0, so on those, hold `CLIENT_READY` until at least 1.5 s after login; a busy server may need longer)
- Interact and Dig Nodes/blocks in the world (along with a long-term memory of the world, the protocol should come with a pathfinder)

> Basically, the goal is a full-fledged protocol that allows a program to do **everything** a Luanti client and player can do (all in a program)

There will also be bindings for other programming languages:

- Python (by wheel(s))
- Go (by IPC)

## Decisions

- **Crates**, split by job (names other than `-proto` and `-client` can still change):
  - `ferris-luanti-proto`: wire types and codecs, no I/O
  - `ferris-luanti-session`: session state, networking, world, pathfinder
  - `ferris-luanti-storage`: long-term memory
  - `ferris-luanti`: the crate programs depend on
  - `ferris-luanti-python` and `ferris-luanti-ipc`: bindings
  - `ferris-luanti-client`: the viewer
- **Language:** English only. Support for other languages is separate from this roadmap
- **Newer servers:** servers newer than 5.18 are allowed, but expect undefined behavior (it might also work just fine)
- **License:** `MIT OR Apache-2.0`
- **First release:** waits until everything in the roadmap is done
- **Async runtime:** Tokio only
- **Storage:** SQLite and PostgreSQL, both from the start
- **Go IPC:** the Go program starts a helper process and exchanges JSON lines over stdio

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
  - Replies are collected as text, with Luanti's own refusals recognized, and `/help` is walked for the list of commands. Not yet tried on servers older than 5.18.0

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
- **done, 2026-11-30** Learn which entities are hostile by observation
  - Unexplained damage is blamed on what is near, shared between suspects, per registered name or player name, kept in memory. Something often near when the player is hurt gathers blame too

### 9. Long-term memory

- **done, 2026-11-30** Storage interface with SQLite and PostgreSQL backends
  - Kept per server name. A SQLite file serves one bot; a PostgreSQL database can be shared
- **done, 2026-11-30** Remember the world, and let the pathfinder use it
  - Map blocks with node names and when last seen. A changed block is written once every 15 seconds at most, and when the client forgets it or disconnects; blocks that did not change are noted as seen together
- **done, 2026-11-30** Remember inventories by location
- **done, 2026-11-30** Remember which entities and players are hostile
  - Blame is recorded automatically; what a program marks it has to store too

### 10. Mods and games

- `3d_armor`, `unified_inventory`, `i3` and `unified_inventory_plus` support
  - **done, 2026-11-30** `unified_inventory` (search, recipes, usages, craft grid) and `unified_inventory_plus` (craft all, clear, rotate, organize)
  - **done, 2026-12-01** `3d_armor` (worn pieces, wearing and taking off, the totals from the Armor page of `sfinv`, `unified_inventory` and `i3`; `i3`'s page shows bars, read by the scales in the mod's code)
  - **done, 2026-12-01** `i3` (item search, recipes and usages, quick crafting; it refuses a `Config::formspec_version` below 6, and the default is 12, the 5.18.0 client's)
- Learn recipes from in-game crafting guides and store them
  - Recipes looked up in `unified_inventory` are stored, and `collect_recipes` reads those of every item, items without one included. The same for `i3`'s guide (`Client::i3()`: `recipes` and `collect_recipes`, announced the same way, so the recorder keeps them)
  - **done, 2026-12-02** Each cell of a recipe keeps how many it takes, from all three guides, and storage keeps it. Recipes stored before read as one of each
- Check against Mineclonia, hostile entities included
- Check against Skyblock: Zero, most complex gameplay
  - **done, 2026-12-01** Test server (`docker/skyblock-test`). Its inventory is `sbz_ui`, a fork of `unified_inventory` built with Flow, with buttons named by their place, so a program has to find them by their picture or tooltip
  - **done, 2026-12-02** Item search, recipes and usages from its inventory (`Client::sbz_ui()`, announced for the recorder). Left: moving a recipe to the craft grid and the craft page's buttons
- Check against Minetest Game, simplest and most common (also tends to have additives, like `logistica`, `technic`, `techage`)
  - **done, 2026-12-06** A test server with a generated world (`generated` in `docker/luanti-test`: Luanti's default map generator, a fixed seed, survival). On it, a path over hills is found and walked, the sea drowns and a path keeps out of it, lava in a cave burns and a path keeps out of it, a trunk, dirt and coal are dug with their tools and collected, and a way over hills that only long-term memory knows is found and walked
  - Left: `logistica`, `technic` and `techage`, each on a server of its own (`technic` and `techage` can run together, but each is tested alone), with helpers for their machines
- Mob mods: `mobs_redo` and every mod on ContentDB that adds mobs with it; `creatura`, `animalia` and the other mods that use it
  - **done, 2026-12-06** Documented what is hostile to a player, read from each mod's source (`docs/mods/`, listed in `docs/README.md`): 75 mods with mobs, sorted by how `mobs_redo` and `creatura` decide to attack. In `mobs_redo` a mob's `type` does not decide it: many "animals" and "npcs" attack on sight
  - Handle `sbt` and `emc` mods (`sbt` runs only on Skyblock: Zero, and contains it's own mobs, and adds a hunger mechanic)
  - Handle `hbhunger`, `stamina`, and other hunger mods (specifically the whole hunger/saturation mechanic)

### 11. Older servers

- Support 5.10.0 to 5.17.x (protocol 46 and later), including zlib data (from alternate source)
- Refuse servers older than 5.10.0 (from alternate source)
- Test against real old servers, reconnecting included (partly from alternate source)

### 12. Bindings

- Review the `ferris-luanti` facade's public API
- JSON form for the session types, such as `Event` and `Config` (the `serde` feature covers only the protocol types so far)
- Shared layer for bindings: worker, events and snapshots as JSON (partly from alternate source)
- Python wheels (partly from alternate source)
- Go: helper process and Go package

### 13. Seeing what the bot sees

- Screenshots from the bot's world data and media
- `ferris-luanti-client`: a connectable viewer

### 14. First release

- Example bot (from alternate source)
- API guide and crate documentation (partly from alternate source)
- Fuzz the decoders
- Publish to crates.io and PyPI

## Separate From the Roadmap

Not planned as part of this project's roadmap, so the first release does not wait for it.

- Other languages: reading the server's translation files (`.tr`, `.po` and `.mo`, with plural forms)
