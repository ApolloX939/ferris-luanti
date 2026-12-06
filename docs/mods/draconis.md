+++
kind = "mod"
id = "draconis"
name = "Draconis"
source = "https://github.com/ElCeejo/draconis"
commit = "5ad66e4"
tested = false

[entities]
hostile = [
    "draconis:fire_dragon",
    "draconis:ice_dragon",
    "draconis:jungle_wyvern",
]
neutral = []
passive = [
    "draconis:egg_fire_dragon_black",
    "draconis:egg_fire_dragon_bronze",
    "draconis:egg_fire_dragon_gold",
    "draconis:egg_fire_dragon_green",
    "draconis:egg_fire_dragon_red",
    "draconis:egg_ice_dragon_light_blue",
    "draconis:egg_ice_dragon_sapphire",
    "draconis:egg_ice_dragon_silver",
    "draconis:egg_ice_dragon_slate",
    "draconis:egg_ice_dragon_white",
]
dangerous = []
+++

# Draconis

Adds terrifying dragons and powerful equipment. It needs [creatura](creatura.md).

## Entities

Sorted by the attack behaviors in `api/behaviors.lua` (`draconis:attack` for dragons, `draconis:wyvern_attack` for the wyvern), which pick a nearby player before any other target.

What the lists do not show:

- **Dragons** attack only once grown (age 20). Wild dragons sleep in their nest until a target comes within 48 nodes (more for bigger dragons), and do not chase one more than 192 nodes from the nest.
- Dragons and wyverns leave alone a player in creative mode, and their owner. A tamed one's owner sets its stance: aggressive (as wild), neutral (attacks only what attacks it) or passive.
- **Fire dragons** breathe fire and **ice dragons** ice, which also change the nodes they hit.
- The **eggs** are entities that do nothing but hatch.

Its nodes were not reviewed.
