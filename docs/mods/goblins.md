+++
kind = "mod"
id = "goblins"
name = "Goblins"
source = "https://gitlab.com/freelikegnu/goblins"
commit = "ce27b15"
tested = false

[entities]
hostile = [
    "goblins:goblin_coal",
    "goblins:goblin_cobble",
    "goblins:goblin_copper",
    "goblins:goblin_diamond",
    "goblins:goblin_digger",
    "goblins:goblin_fungiler",
    "goblins:goblin_gobdog",
    "goblins:goblin_gobdog_aggro",
    "goblins:goblin_gold",
    "goblins:goblin_hoarder",
    "goblins:goblin_iron",
    "goblins:goblin_snuffer",
]
neutral = []
passive = []
dangerous = []
+++

# Goblins

(Respectfully) Destructive! Goblin NPCs burrow underground, build lairs, set traps and cultivate foodstuffs.  They like to steal torches!. It can use [mobs_redo](mobs_redo.md), and registers its mobs only when it is there.

## Entities

Sorted by mobs_redo's rules, as [mobs_redo](mobs_redo.md) explains: what a mob's definition sets, followed through its own code where it has any.

What the lists do not show:

- Besides attacking players on sight as mobs_redo mobs, **goblins** turn on a player who wields a weapon near them (setting `goblins_aggro_on_wield`, on by default) and keep score of players in their territory.

Its nodes were not reviewed.
