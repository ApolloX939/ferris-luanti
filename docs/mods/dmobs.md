+++
kind = "mod"
id = "dmobs"
name = "Dmobs"
source = "https://codeberg.org/tenplus1/dmobs"
commit = "9997569"
tested = false

[entities]
hostile = [
    "dmobs:dragon",
    "dmobs:dragon1",
    "dmobs:dragon2",
    "dmobs:dragon3",
    "dmobs:dragon4",
    "dmobs:dragon_great",
    "dmobs:fox",
    "dmobs:golem",
    "dmobs:golem_friendly",
    "dmobs:ogre",
    "dmobs:orc",
    "dmobs:orc2",
    "dmobs:pig_evil",
    "dmobs:rat",
    "dmobs:skeleton",
    "dmobs:treeman",
    "dmobs:wasp",
    "dmobs:wasp_leader",
    "dmobs:waterdragon",
    "dmobs:waterdragon_2",
    "dmobs:whale",
    "dmobs:wyvern",
]
neutral = [
    "dmobs:badger",
    "dmobs:dragon_black",
    "dmobs:dragon_blue",
    "dmobs:dragon_great_tame",
    "dmobs:dragon_green",
    "dmobs:dragon_red",
    "dmobs:elephant",
    "dmobs:panda",
    "dmobs:tortoise",
]
passive = [
    "dmobs:gnorm",
    "dmobs:hedgehog",
    "dmobs:nyan",
    "dmobs:owl",
    "dmobs:pig",
]
dangerous = [
    "dmobs:fire",
    "dmobs:ice",
    "dmobs:lightning",
    "dmobs:poison",
    "dmobs:sting",
]
+++

# Dmobs

Release many new Dragons, Monsters and Animals into your world. It needs [mobs_redo](mobs_redo.md).

## Entities

Sorted by mobs_redo's rules, as [mobs_redo](mobs_redo.md) explains: what a mob's definition sets, followed through its own code where it has any.

What the lists do not show:

- The **tame dragons** (`dragon_red`, `dragon_black`, `dragon_green`, `dragon_blue`, `dragon_great_tame`) hatch from eggs or spawn eggs tamed and owned, so they leave players alone unless hit; the wild ones (`dragon1` to `dragon4`, `dragon_great`) attack on sight.
- `dmobs:badger` attacks a player unprovoked only rarely: it looks for a target in 2% of seconds (`attack_chance` 98).
- `dmobs:elephant` attacks a player unprovoked only rarely: it looks for a target in 2% of seconds (`attack_chance` 98).
- `dmobs:panda` attacks a player unprovoked only rarely: it looks for a target in 2% of seconds (`attack_chance` 98).
- **`dmobs:pig_evil`** explodes instead of biting when the `dmobs.destructive` setting is on.
- `dmobs:tortoise` attacks a player unprovoked only rarely: it looks for a target in 1% of seconds (`attack_chance` 99).
- The **dangerous** entities are projectiles, shot by its mobs or thrown by players, that hurt a player they hit.

Its nodes were not reviewed.
