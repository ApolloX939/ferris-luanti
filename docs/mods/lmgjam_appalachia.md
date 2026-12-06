+++
kind = "mod"
id = "lmgjam_appalachia"
name = "Louisville Makes Games Appalachia Modpack"
source = "https://github.com/Xanthus1/lmg-appalachia-modpack"
commit = "c09925c"
tested = false

[entities]
hostile = [
    "lmgjam_hidebehind:hidebehind",
]
neutral = []
passive = [
    "lmgjam_notloc_alpac_alachia:alpaca",
]
dangerous = []
+++

# Louisville Makes Games Appalachia Modpack

A modpack made for a 2025 game jam, set in Appalachia. It needs [creatura](creatura.md), and Animalia for some of its behaviors.

## Entities

- The **hidebehind** sneaks toward any nearby player, hiding and peeking, and hits in melee (`sneak_towards_player` in `lmgjam_hidebehind/api/mob_ai.lua`), for 3.
- The **alpaca** wanders, breeds, follows its owner and flees.

Its nodes were not reviewed.
