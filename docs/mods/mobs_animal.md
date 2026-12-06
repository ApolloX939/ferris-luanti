+++
kind = "mod"
id = "mobs_animal"
name = "Mobs Animal"
source = "https://codeberg.org/tenplus1/mobs_animal"
commit = "49a43c8"
tested = false

[entities]
hostile = []
neutral = [
    "mobs_animal:cow",
    "mobs_animal:kitten",
    "mobs_animal:panda",
    "mobs_animal:pumba",
]
passive = [
    "mobs_animal:bee",
    "mobs_animal:bunny",
    "mobs_animal:chicken",
    "mobs_animal:penguin",
    "mobs_animal:rat",
    "mobs_animal:sheep_black",
    "mobs_animal:sheep_blue",
    "mobs_animal:sheep_brown",
    "mobs_animal:sheep_cyan",
    "mobs_animal:sheep_dark_green",
    "mobs_animal:sheep_dark_grey",
    "mobs_animal:sheep_green",
    "mobs_animal:sheep_grey",
    "mobs_animal:sheep_magenta",
    "mobs_animal:sheep_orange",
    "mobs_animal:sheep_pink",
    "mobs_animal:sheep_red",
    "mobs_animal:sheep_violet",
    "mobs_animal:sheep_white",
    "mobs_animal:sheep_yellow",
]
dangerous = [
    "mobs_animal:egg_entity",
]
+++

# Mobs Animal

Adds farm animals. It needs [mobs_redo](mobs_redo.md).

## Entities

Sorted by mobs_redo's rules, as [mobs_redo](mobs_redo.md) explains: what a mob's definition sets, followed through its own code where it has any.

What the lists do not show:

- `mobs_animal:cow` attacks a player unprovoked only rarely: it looks for a target in 2% of seconds (`attack_chance` 98).
- `mobs_animal:kitten` attacks only `mobs_animal:rat`, and players only when hit.
- `mobs_animal:panda` attacks a player unprovoked only rarely: it looks for a target in 10% of seconds (`attack_chance` 90).
- `mobs_animal:pumba` attacks a player unprovoked only rarely: it looks for a target in 5% of seconds (`attack_chance` 95).
- The **dangerous** entities are projectiles, shot by its mobs or thrown by players, that hurt a player they hit.

Its nodes were not reviewed.
