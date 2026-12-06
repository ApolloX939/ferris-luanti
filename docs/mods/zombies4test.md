+++
kind = "mod"
id = "zombies4test"
name = "Zombies4Test ( Reload )"
source = "https://github.com/duckpixeloficial/zombies4test_reload"
commit = "bb4afb6"
tested = false

[entities]
hostile = [
    "zombies4test:boomer",
    "zombies4test:clown_zombie",
    "zombies4test:crawlerzombie",
    "zombies4test:doctorzombie",
    "zombies4test:juggernaut",
    "zombies4test:jumperzombie",
    "zombies4test:lumberjackzombie",
    "zombies4test:militaryzombie",
    "zombies4test:minerzombie",
    "zombies4test:policezombie",
    "zombies4test:runner",
    "zombies4test:spitterzombie",
    "zombies4test:survivorzombie",
    "zombies4test:tankzombie",
    "zombies4test:walkingzombie",
]
neutral = [
    "zombies4test:bride",
]
passive = [
    "zombies4test:ztrader",
]
dangerous = [
    "zombies4test:spitter_arrow",
]
+++

# Zombies4Test ( Reload )

Adding zombies, structures and weapons to your world. It needs [mobs_redo](mobs_redo.md).

## Entities

Sorted by mobs_redo's rules, as [mobs_redo](mobs_redo.md) explains: what a mob's definition sets, followed through its own code where it has any.

What the lists do not show:

- `zombies4test:bride` attacks a player unprovoked only rarely: it looks for a target in 5% of seconds (`attack_chance` 95).
- The **dangerous** entities are projectiles, shot by its mobs or thrown by players, that hurt a player they hit.

Its nodes were not reviewed.
