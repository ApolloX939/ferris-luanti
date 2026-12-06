+++
kind = "mod"
id = "mobs_sky"
name = "Sky Mobs"
source = "https://codeberg.org/tenplus1/mobs_sky"
commit = "70f112a"
tested = false

[entities]
hostile = []
neutral = [
    "mobs_bat:bat",
]
passive = [
    "mobs_birds:bird_lg",
    "mobs_birds:bird_sm",
    "mobs_birds:gull",
    "mobs_butterfly:butterfly",
]
dangerous = []
+++

# Sky Mobs

Sky Mobs for Mobs Redo. It needs [mobs_redo](mobs_redo.md).

## Entities

Sorted by mobs_redo's rules, as [mobs_redo](mobs_redo.md) explains: what a mob's definition sets, followed through its own code where it has any.

What the lists do not show:

- `mobs_bat:bat` attacks a player unprovoked only rarely: it looks for a target in 5% of seconds (`attack_chance` 95).

Its nodes were not reviewed.
