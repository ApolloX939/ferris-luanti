+++
kind = "mod"
id = "mob_horse"
name = "Mob Horse"
source = "https://codeberg.org/tenplus1/mob_horse"
commit = "aa3ad5e"
tested = false

[entities]
hostile = []
neutral = [
    "mob_horse:horse",
]
passive = []
dangerous = []
+++

# Mob Horse

Adds rideable horse. It needs [mobs_redo](mobs_redo.md).

## Entities

Sorted by mobs_redo's rules, as [mobs_redo](mobs_redo.md) explains: what a mob's definition sets, followed through its own code where it has any.

What the lists do not show:

- `mob_horse:horse` attacks a player unprovoked only rarely: it looks for a target in 5% of seconds (`attack_chance` 95).

Its nodes were not reviewed.
