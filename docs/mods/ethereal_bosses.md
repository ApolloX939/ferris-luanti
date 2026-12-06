+++
kind = "mod"
id = "ethereal_bosses"
name = "Mobs Ethereal Bosses"
source = "https://github.com/duckpixeloficial/ethereal_bosses_reworked"
commit = "22d629e"
tested = false

[entities]
hostile = [
    "ethereal_bosses:crazymushroom",
    "ethereal_bosses:depthseye",
    "ethereal_bosses:frostyqueen",
    "ethereal_bosses:heated",
    "ethereal_bosses:icemonster",
    "ethereal_bosses:nature_guardian",
]
neutral = []
passive = [
    "ethereal_bosses:elder",
    "ethereal_bosses:fungs",
    "ethereal_bosses:pixies_blue",
    "ethereal_bosses:pixies_green",
    "ethereal_bosses:pixies_red",
]
dangerous = [
    "ethereal_bosses:heated_fire",
    "ethereal_bosses:mushroom_shot",
]
+++

# Mobs Ethereal Bosses

Adds 3 bosses to some biomes. It needs [mobs_redo](mobs_redo.md).

## Entities

Sorted by mobs_redo's rules, as [mobs_redo](mobs_redo.md) explains: what a mob's definition sets, followed through its own code where it has any.

What the lists do not show:

- The **dangerous** entities are projectiles, shot by its mobs or thrown by players, that hurt a player they hit.
- Projectiles that do not hurt a player they hit are left out: `ethereal_bosses:snowflake`.

Its nodes were not reviewed.
