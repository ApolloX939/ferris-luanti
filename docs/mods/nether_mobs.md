+++
kind = "mod"
id = "nether_mobs"
name = "Nether Mobs"
source = "https://github.com/GreenDirkfried/minetest-nether-monsters"
commit = "8da3b73"
tested = false

[entities]
hostile = [
    "nether_mobs:dragon",
    "nether_mobs:netherman",
    "nether_mobs:tamed_dragon",
]
neutral = []
passive = []
dangerous = [
    "nether_mobs:dragon_breath",
]
+++

# Nether Mobs

Add monsters and dragons to your nether world. It needs [mobs_redo](mobs_redo.md).

## Entities

Sorted by mobs_redo's rules, as [mobs_redo](mobs_redo.md) explains: what a mob's definition sets, followed through its own code where it has any.

What the lists do not show:

- The **dangerous** entities are projectiles, shot by its mobs or thrown by players, that hurt a player they hit.

Its nodes were not reviewed.
