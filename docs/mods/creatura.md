+++
kind = "mod"
id = "creatura"
name = "Creatura"
source = "https://github.com/ElCeejo/creatura"
commit = "4eb507c"
tested = false

[entities]
hostile = []
neutral = []
passive = []
dangerous = []
+++

# Creatura

A library for animal mobs, by the author of [Animalia](animalia.md). It has no mobs of its own.

## How a creatura mob decides to attack

Creatura has no rule for it. Each mob has a `utility_stack`, a list of behaviors that each score how much they want to run; the highest runs. Whether a mob attacks players depends on the behaviors its mod gives it, so each mod's file says what its mobs do, read from those behaviors.

Many Creatura mods reuse Animalia's behaviors: its `basic_attack` picks a nearby player only for a mob with `attacks_players`, and otherwise attacks other mobs from its `attack_list`, or whoever punched it when the mob sets that.

## Mods that use it

As of 2026-12-06, ContentDB lists six mods that need it, each with a file: [animalia](animalia.md), [draconis](draconis.md), [manny](manny.md), [spiradilus](spiradilus.md), [livingslimes](livingslimes.md) and [lmgjam_appalachia](lmgjam_appalachia.md).

Six more can use it but add no mobs of their own: [`infectious`](https://content.luanti.org/packages/KPCOFGS/infectious/), [`mob_biome_mapper`](https://content.luanti.org/packages/Neuromancer/mob_biome_mapper/), [`mob_biomedb_mapper`](https://content.luanti.org/packages/Neuromancer/mob_biomedb_mapper/), [`ragdoll`](https://content.luanti.org/packages/epCode/ragdoll/), [`sns`](https://content.luanti.org/packages/margo/sns/) and [`variety_fork`](https://content.luanti.org/packages/awuuwa/variety_fork/) (which spawns Animalia's mobs in more places).

mobs_redo mobs attack Creatura mobs too: monsters attack any of them, and other mobs only one attacking their owner.
