+++
kind = "mod"
id = "livingslimes"
name = "Living Slimes"
source = "https://github.com/EmptyStar/livingslimes"
commit = "08b2883"
tested = false

[entities]
hostile = [
    "livingslimes:dark_slime",
    "livingslimes:grass_slime",
    "livingslimes:ice_slime",
    "livingslimes:lava_slime",
    "livingslimes:poison_slime",
    "livingslimes:savanna_slime",
]
neutral = [
    "livingslimes:algae_slime",
    "livingslimes:mineral_slime",
    "livingslimes:ocean_slime",
]
passive = []
dangerous = []
+++

# Living Slimes

Adds living slime mobs. It needs [creatura](creatura.md).

## Entities

Sorted by the behaviors each slime gets in `slimes/` (defined in `behaviors.lua`): `attack`, `poison` and `fire` go for any player within the slime's tracking range; `neutral` only for a player who has attacked it.

What the lists do not show:

- The **poison slime** has a poison attack and the **lava slime** a fire attack. Poison can be turned off with `livingslimes.allow_poison`.
- The server setting `livingslimes.allow_attack` (on by default) turns every slime's attack off, as does turning damage off.
- Slimes eat and digest items and nodes; some dig.

Its nodes were not reviewed.
