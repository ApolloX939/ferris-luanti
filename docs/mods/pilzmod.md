+++
kind = "mod"
id = "pilzmod"
name = "pilzmod"
source = "https://github.com/phseiff/pilzmod"
commit = "6e36734"
tested = false

[entities]
hostile = [
    "pilzmod:boss_brown",
    "pilzmod:boss_red",
    "pilzmod:mime_brown",
    "pilzmod:mime_red",
]
neutral = []
passive = []
dangerous = []
+++

# pilzmod

a spreading mushroom biome which you can spawn into the world, with its own monsters and a boss you need to slay to stop the biome's growth. Best played with bow & armor mod and after reading manual. It needs [mobs_redo](mobs_redo.md).

## Entities

Sorted by mobs_redo's rules, as [mobs_redo](mobs_redo.md) explains: what a mob's definition sets, followed through its own code where it has any.

What the lists do not show:

- The **bosses** (`pilzmod:boss_brown`, `boss_red`) are set `passive`, but their own code makes any player in range their target every step, so they are hostile.

Its nodes were not reviewed.
