+++
kind = "mod"
id = "throwable_bombs"
name = "Throwable Bombs"
source = "https://content.luanti.org/packages/DragonWrangler/throwable_bombs/"
commit = "release 25081"
tested = false

[entities]
hostile = [
    "throwable_bombs:dungeon_master",
]
neutral = []
passive = []
dangerous = [
    "throwable_bombs:fireball",
]
+++

# Throwable Bombs

adds a cave expansion tool, a throwable tnt stick, a throwable smoke bomb, and a mob throws tnt. It needs [mobs_redo](mobs_redo.md).

## Entities

Sorted by mobs_redo's rules, as [mobs_redo](mobs_redo.md) explains: what a mob's definition sets, followed through its own code where it has any.

What the lists do not show:

- The **dangerous** entities are projectiles, shot by its mobs or thrown by players, that hurt a player they hit.
- Projectiles that do not hurt a player they hit are left out: `throwable_bombs:bomb`, `throwable_bombs:bomb_arrow`.

Its nodes were not reviewed.
