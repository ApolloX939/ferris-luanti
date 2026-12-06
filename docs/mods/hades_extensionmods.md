+++
kind = "mod"
id = "hades_extensionmods"
name = "Mods pack for Hades Revisited"
source = "https://github.com/sfence/hades_extensionmods"
commit = "cfde2ea"
tested = false

[entities]
hostile = [
    "hades_animals:cow",
    "hades_animals:panda",
    "hades_animals:pumba",
]
neutral = [
    "hades_animals:kitten",
]
passive = [
    "hades_animals:bee",
    "hades_animals:bunny",
    "hades_animals:chicken",
    "hades_animals:penguin",
    "hades_animals:rat",
    "hades_animals:sheep_black",
    "hades_animals:sheep_blue",
    "hades_animals:sheep_brown",
    "hades_animals:sheep_cyan",
    "hades_animals:sheep_dark_green",
    "hades_animals:sheep_dark_grey",
    "hades_animals:sheep_green",
    "hades_animals:sheep_grey",
    "hades_animals:sheep_magenta",
    "hades_animals:sheep_orange",
    "hades_animals:sheep_pink",
    "hades_animals:sheep_red",
    "hades_animals:sheep_violet",
    "hades_animals:sheep_white",
    "hades_animals:sheep_yellow",
    "hades_horse:horse",
]
dangerous = [
    "hades_animals:egg_entity",
]
+++

# Mods pack for Hades Revisited

Pack of mods for subgame Hades Revisited. It needs [mobs_redo](mobs_redo.md).

## Entities

Sorted by mobs_redo's rules, as [mobs_redo](mobs_redo.md) explains: what a mob's definition sets, followed through its own code where it has any.

What the lists do not show:

- `hades_animals:kitten` attacks only `hades_animals:rat`, `hades_better_rat:rat`, and players only when hit.
- The mobs are in two of its submodules, read at their pinned commits: `hades_animal` (6815f7f, a port of mobs_animal) and `hades_horse` (c8f2589).
- The **dangerous** entities are projectiles, shot by its mobs or thrown by players, that hurt a player they hit.

Its nodes were not reviewed.
