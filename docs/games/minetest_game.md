+++
kind = "game"
id = "minetest_game"
name = "Minetest Game"
source = "https://github.com/luanti-org/minetest_game"
commit = "9e895af"
tested = true

[entities]
hostile = []
neutral = []
passive = []
dangerous = []

[[dangerous_nodes]]
name = "default:lava_source"
hazards = ["damage", "drowning"]
damage = 8

[[dangerous_nodes]]
name = "default:lava_flowing"
hazards = ["damage", "drowning"]
damage = 8

[[dangerous_nodes]]
name = "fire:basic_flame"
hazards = ["damage"]
damage = 4

[[dangerous_nodes]]
name = "fire:permanent_flame"
hazards = ["damage"]
damage = 4

[[dangerous_nodes]]
name = "default:water_source"
hazards = ["drowning"]

[[dangerous_nodes]]
name = "default:water_flowing"
hazards = ["drowning"]

[[dangerous_nodes]]
name = "default:river_water_source"
hazards = ["drowning"]

[[dangerous_nodes]]
name = "default:river_water_flowing"
hazards = ["drowning"]

[[dangerous_nodes]]
name = "tnt:tnt_burning"
hazards = ["explodes"]
when = "TNT is enabled: `enable_tnt`, which by default is on only in singleplayer"

[[dangerous_nodes]]
name = "tnt:gunpowder_burning"
hazards = ["explodes"]
when = "TNT is enabled: it lights TNT it reaches"
+++

# Minetest Game

The game that comes with Luanti, and the one the main test server runs (with a flat, bare world).

## Entities

There are no creatures: Minetest Game has no mobs of its own, so a server that has some has a mod for them. Its entities are dropped items (`__builtin:item`), boats (`boats:boat`) and carts (`carts:cart`), none of which hurts anyone.

## Dangerous nodes

- **Lava** hurts 8 a second and drowns. On Luanti's default map generator (v7) it is found only underground: large caves, from y -33 down, are half of them flooded, with water or lava (the biomes' `node_cave_liquid`).
- **Fire** hurts 4 a second, the basic flame and the permanent one alike.
- **Water**, in the sea and in rivers, drowns.
- **TNT** explodes when lit, hurting by distance from it. It is only there when `enable_tnt` is on, which by default it is only in singleplayer, so a server does not have it unless it sets that. Burning gunpowder is a fuse that lights it.

The game's inventory is [sfinv](../mods/sfinv.md).
