+++
kind = "mod"
id = "gardenarmy"
name = "Garden Army"
source = "https://codeberg.org/Kguille/garden_army"
commit = "ed031c7"
tested = false

[entities]
hostile = []
neutral = [
    "gardenarmy:blastberry",
    "gardenarmy:buriedtuber",
    "gardenarmy:clover",
    "gardenarmy:corn",
    "gardenarmy:firespitter",
    "gardenarmy:frostspitter",
    "gardenarmy:gascap",
    "gardenarmy:groundspikes",
    "gardenarmy:melon",
    "gardenarmy:mistcap",
    "gardenarmy:seedspitter",
    "gardenarmy:snapplant",
    "gardenarmy:soldierpea",
    "gardenarmy:spikebloom",
    "gardenarmy:timidcap",
    "gardenarmy:watercap",
]
passive = [
    "gardenarmy:margaret",
    "gardenarmy:slamgourd",
    "gardenarmy:solarcap",
    "gardenarmy:sunbloom",
]
dangerous = [
    "gardenarmy:butter",
    "gardenarmy:firepea",
    "gardenarmy:gascapspore",
    "gardenarmy:greenspore",
    "gardenarmy:icepea",
    "gardenarmy:longrangespore",
    "gardenarmy:melonprojectile",
    "gardenarmy:pea",
    "gardenarmy:spike",
    "gardenarmy:spore",
]
+++

# Garden Army

Plants that shoot and defend you. It needs [mobs_redo](mobs_redo.md).

## Entities

Sorted by mobs_redo's rules, as [mobs_redo](mobs_redo.md) explains: what a mob's definition sets, followed through its own code where it has any.

What the lists do not show:

- Its plants grow from seeds, which are spawn eggs: a seed planted normally makes a tamed plant owned by the planter, which fights only what punches it. A seed planted while sneaking makes a wild plant, which attacks players on sight.
- Its projectiles hurt players only when the server sets `gardenarmy_player_harm`; `gardenarmy_plants_loyalty` makes tamed plants attack what their owner punches.
- The **dangerous** entities are projectiles, shot by its mobs or thrown by players, that hurt a player they hit.

Its nodes were not reviewed.
