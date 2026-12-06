+++
kind = "mod"
id = "technic"
name = "Technic"
source = "https://github.com/mt-mods/technic"
commit = "403d7b9"
tested = true

[entities]
hostile = []
neutral = []
passive = []
dangerous = []

[[dangerous_nodes]]
group = "radioactive"
hazards = ["radiation"]
when = "3d_armor is loaded, or enable_radiation_protection is off"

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

Machines, power and nuclear reactors. This is `mt-mods/technic`, the maintained one; the older `minetest-mods/technic` reads the same for these hazards, but its power monitor never finds its network. Its entities (`technic:damage_entity`, `technic:frame_entity`) are part of how it works, not creatures.

## Dangerous nodes

- **Radiation**: a node in the `radioactive` group hurts a player from a distance, less through shielding nodes between them (each node's shielding is in `technic/radiation.lua`). Uranium ore and blocks, a running nuclear reactor and corium are radioactive. Damage to entities other than players is a setting (`enable_entity_radiation_damage`).
- The group's value is the source's strength: it hurts strength² / distance² HP a second (to the player's middle, a node above their feet), and nothing under 0.2, so a source reaches about 2.2 × strength nodes. A uranium block is natural uranium, strength 4 (technic replaces `technic_worldgen`'s 2), so it hurts up to about 9 nodes away. Lead and other dense blocks between cut it a little each (two lead blocks by about a third).
- **Only with 3d_armor, by default**: with `enable_radiation_protection` on (the default), radiation hurts a player only through the `radiation` armor group, which 3d_armor gives (less with radiation armor). With technic alone, radiation hurts no player. Once hurt, a player keeps taking damage for a while after leaving (`enable_longterm_radiation_damage`, on by default).
- **Corium**, the molten core of a reactor that failed, hurts 6 a second, drowns, and is strongly radioactive.
