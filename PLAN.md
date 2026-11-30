# [Ferris Luanti](README.md) > Plan

Keep this file updated (mark things, e.g.: "- **done, 2026-11-30** The topic of nodes, liquids, entities, just an example" )

## Protocol

Based on 5.18, with support back to 5.10 (older servers will be denied by us)

Things we need to plan for in `ferris-luanti-proto`:

- Async
- JSON compatible format (mostly for IPC)
- SQLite and/or PostgreSQL (for long-term memory/storage)
- Use the item and node definitions and media the server sends (for tool info and hazards, plus a later feature of screenshots and a connectable `ferris-luanti-client` that can see what the bot sees, as if the bot were a real player on a Luanti client)
- Learn what the server doesn't send: recipes (from in-game crafting guides, where present) and which entities are hostile (by observation)

### End-Goal

The `ferris-luanti-proto` crate should give a program the ability to:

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
