+++
kind = "mod"
id = "nssm_extra"
name = "Nssm Extra"
source = "https://codeberg.org/tenplus1/nssm_extra"
commit = "7d1e269"
tested = false

[entities]
hostile = [
    "nssm:albino_spider",
    "nssm:berinhog",
    "nssm:black_scorpion",
    "nssm:chog",
    "nssm:crystal_slug",
    "nssm:flust",
    "nssm:icelizard",
    "nssm:kele",
    "nssm:pelagia",
    "nssm:pumpkid",
    "nssm:river_lord",
    "nssm:salamander",
    "nssm:silver_sandonisc",
    "nssm:silversand_dragon",
    "nssm:tartacacia",
]
neutral = []
passive = []
dangerous = [
    "nssm:crystal_gas_arrow",
    "nssm:pumpkid_bomb",
]
+++

# Nssm Extra

Even more creatures to add into your worlds. It needs [mobs_redo](mobs_redo.md).

## Entities

Sorted by mobs_redo's rules, as [mobs_redo](mobs_redo.md) explains: what a mob's definition sets, followed through its own code where it has any.

What the lists do not show:

- `nssm:black_scorpion` attacks on sight only at night (`docile_by_day`).
- The **dangerous** entities are projectiles, shot by its mobs or thrown by players, that hurt a player they hit.
- Projectiles that do not hurt a player they hit are left out: `nssm:lava_block_bomb`.

Its nodes were not reviewed.
