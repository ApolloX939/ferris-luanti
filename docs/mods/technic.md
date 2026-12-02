+++
kind = "mod"
id = "technic"
name = "Technic"
source = "https://github.com/minetest-mods/technic"
commit = "856ee6a"
tested = false

[entities]
hostile = []
neutral = []
passive = []
dangerous = []

[[dangerous_nodes]]
group = "radioactive"
hazards = ["radiation"]

[[dangerous_nodes]]
name = "technic:corium_source"
hazards = ["damage", "drowning", "radiation"]
damage = 6

[[dangerous_nodes]]
name = "technic:corium_flowing"
hazards = ["damage", "drowning", "radiation"]
damage = 6
+++

# Technic

Machines, power and nuclear reactors. Its entities (`technic:damage_entity`, `technic:frame_entity`) are part of how it works, not creatures.

## Dangerous nodes

- **Radiation**: a node in the `radioactive` group hurts a player from a distance, less through shielding nodes between them (each node's shielding is in `technic/radiation.lua`). Uranium ore and blocks, a running nuclear reactor and corium are radioactive. Damage to entities other than players is a setting (`enable_entity_radiation_damage`).
- **Corium**, the molten core of a reactor that failed, hurts 6 a second, drowns, and is strongly radioactive.
