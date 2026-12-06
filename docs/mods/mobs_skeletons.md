+++
kind = "mod"
id = "mobs_skeletons"
name = "Mobs Skeletons"
source = "https://codeberg.org/tenplus1/mobs_skeletons"
commit = "b6adb55"
tested = false

[entities]
hostile = [
    "mobs_skeletons:skeleton",
    "mobs_skeletons:skeleton_archer",
    "mobs_skeletons:skeleton_archer_dark",
]
neutral = []
passive = []
dangerous = [
    "mobs_skeletons:arrow",
]
+++

# Mobs Skeletons

Adds three skeletons to the world. It needs [mobs_redo](mobs_redo.md).

## Entities

Sorted by mobs_redo's rules, as [mobs_redo](mobs_redo.md) explains: what a mob's definition sets, followed through its own code where it has any.

What the lists do not show:

- The **dangerous** entities are projectiles, shot by its mobs or thrown by players, that hurt a player they hit.

Its nodes were not reviewed.
