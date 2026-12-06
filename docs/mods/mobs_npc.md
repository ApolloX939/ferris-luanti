+++
kind = "mod"
id = "mobs_npc"
name = "Mobs NPC"
source = "https://codeberg.org/tenplus1/mobs_npc"
commit = "7b71dcb"
tested = false

[entities]
hostile = [
    "mobs_npc:igor",
]
neutral = [
    "mobs_npc:npc",
    "mobs_npc:trader",
]
passive = []
dangerous = []
+++

# Mobs NPC

Adds simple NPC and Trader. It needs [mobs_redo](mobs_redo.md).

## Entities

Sorted by mobs_redo's rules, as [mobs_redo](mobs_redo.md) explains: what a mob's definition sets, followed through its own code where it has any.

What the lists do not show:

- **`mobs_npc:igor`** attacks on sight unless the server sets `mobs_npc_peaceful_igor`; then he only fights back.

Its nodes were not reviewed.
