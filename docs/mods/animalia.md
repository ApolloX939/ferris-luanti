+++
kind = "mod"
id = "animalia"
name = "Animalia"
source = "https://github.com/ElCeejo/animalia"
commit = "5895f40"
tested = false

[entities]
hostile = [
    "animalia:grizzly_bear",
]
neutral = [
    "animalia:frog",
    "animalia:wolf",
]
passive = [
    "animalia:bat",
    "animalia:cat",
    "animalia:chicken",
    "animalia:cow",
    "animalia:fox",
    "animalia:horse",
    "animalia:opossum",
    "animalia:owl",
    "animalia:pig",
    "animalia:rat",
    "animalia:reindeer",
    "animalia:sheep",
    "animalia:song_bird",
    "animalia:tropical_fish",
    "animalia:turkey",
]
dangerous = []
+++

# Animalia

Brings a plethora of wildlife and expands exploration. It needs [creatura](creatura.md).

## Entities

Sorted by each mob's behaviors (`utility_stack` in `mobs/`, the behaviors in `api/mob_ai.lua`). Only the grizzly bear has `attacks_players`, so only it goes for a player on sight; the others with an attack hunt other mobs from their `attack_list`, or what punched them.

What the lists do not show:

- The **grizzly bear** leaves alone a player in creative mode, and attacks only while wandering (a tamed one told to follow or stay does not).
- A **wolf** attacks whoever punches it. Tamed wolves follow their owner.
- One of the **frog**'s three kinds poisons a player who punches it. Frogs attack nothing.
- The **fox** and **opossum** hunt small animals (the opossum rats), and the **owl** rats and song birds. The **cat**, fox and opossum run from a player who punches them, and the fox from any player near it.
