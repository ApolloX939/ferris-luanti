+++
kind = "mod"
id = "mobs_mime"
name = "mime (flux's fork)"
source = "https://github.com/fluxionary/minetest-mobs_mime"
commit = "24658e2"
tested = false

[entities]
hostile = []
neutral = [
    "mobs_mime:mime",
]
passive = []
dangerous = []
+++

# mime (flux's fork)

adds a monster mimicking its surrounding nodes. It needs [mobs_redo](mobs_redo.md).

## Entities

Sorted by mobs_redo's rules, as [mobs_redo](mobs_redo.md) explains: what a mob's definition sets, followed through its own code where it has any.

What the lists do not show:

- `mobs_mime:mime` attacks a player unprovoked only rarely: it looks for a target in 1% of seconds (`attack_chance` 99).
- Projectiles that do not hurt a player they hit are left out: `mobs_mime:glue_arrow`.

Its nodes were not reviewed.
