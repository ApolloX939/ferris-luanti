+++
kind = "mod"
id = "alien_material"
name = "Alien Material"
source = "https://gitlab.com/debiankaios/alien_material"
commit = "02cad6f"
tested = false

[entities]
hostile = [
    "alien_material:alien",
]
neutral = []
passive = []
dangerous = [
    "alien_material:alien_mese_arrow",
]
+++

# Alien Material

Adds new blocks, items, and tools from aliens. A new time begins. It can use [mobs_redo](mobs_redo.md), and registers its mobs only when it is there.

## Entities

Sorted by mobs_redo's rules, as [mobs_redo](mobs_redo.md) explains: what a mob's definition sets, followed through its own code where it has any.

What the lists do not show:

- The **dangerous** entities are projectiles, shot by its mobs or thrown by players, that hurt a player they hit.

Its nodes were not reviewed.
