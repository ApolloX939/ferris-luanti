+++
kind = "mod"
id = "ocular_networks"
name = "Ocular Networks"
source = "https://github.com/mt-historical/ocular_networks"
commit = "39c3a41"
tested = false

[entities]
hostile = [
    "ocular_networks:drone",
]
neutral = []
passive = []
dangerous = [
    "ocular_networks:drone_proj",
]
+++

# Ocular Networks

Draw power from the world, and use it to power machines and tools. It can use [mobs_redo](mobs_redo.md), and registers its mobs only when it is there.

## Entities

Sorted by mobs_redo's rules, as [mobs_redo](mobs_redo.md) explains: what a mob's definition sets, followed through its own code where it has any.

What the lists do not show:

- The **dangerous** entities are projectiles, shot by its mobs or thrown by players, that hurt a player they hit.

Its nodes were not reviewed.
