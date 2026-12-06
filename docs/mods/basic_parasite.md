+++
kind = "mod"
id = "basic_parasite"
name = "HCBP 18_01 Parasite"
source = "https://content.luanti.org/packages/Soundwavez/basic_parasite/"
commit = "release 25188"
tested = false

[entities]
hostile = [
    "basic_parasite:entity_chaser",
]
neutral = []
passive = [
    "basic_parasite:entity_name",
]
dangerous = []
+++

# HCBP 18_01 Parasite

Adds an injector holding a contagious blood parasite, to use on others. It needs [mobs_redo](mobs_redo.md) but makes its entities without it; it has no public repository, so it was read from its ContentDB release.

## Entities

Both entities head for any player within 50 nodes.

- The **chaser** infects a player it comes within 2 nodes of, which changes their skin and hurts them 1 a second while it stays that close. While anyone has used the injector in the last 6 seconds, every player within 10 nodes of a chaser also loses 6 health each server step.
- The other entity (`entity_name`) follows players but does them no harm.
