+++
kind = "mod"
id = "mobs_monster"
name = "Mobs Monster"
source = "https://codeberg.org/tenplus1/mobs_monster"
commit = "6661b6d"
tested = false

[entities]
hostile = [
    "mobs_monster:dirt_monster",
    "mobs_monster:dungeon_master",
    "mobs_monster:fire_spirit",
    "mobs_monster:land_guard",
    "mobs_monster:lava_flan",
    "mobs_monster:mese_monster",
    "mobs_monster:obsidian_flan",
    "mobs_monster:oerkki",
    "mobs_monster:sand_monster",
    "mobs_monster:spider",
    "mobs_monster:stone_monster",
    "mobs_monster:tree_monster",
]
neutral = []
passive = []
dangerous = [
    "mobs_monster:cobweb",
    "mobs_monster:fireball",
    "mobs_monster:mese_arrow",
    "mobs_monster:obsidian_arrow",
]
+++

# Mobs Monster

Adds many types of monster. It needs [mobs_redo](mobs_redo.md).

## Entities

Sorted by mobs_redo's rules, as [mobs_redo](mobs_redo.md) explains: what a mob's definition sets, followed through its own code where it has any.

What the lists do not show:

- The **dangerous** entities are projectiles, shot by its mobs or thrown by players, that hurt a player they hit.

Its nodes were not reviewed.
