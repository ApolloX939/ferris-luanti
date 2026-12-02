+++
kind = "mod"
id = "3d_armor"
name = "3D Armor"
source = "https://github.com/minetest-mods/3d_armor"
commit = "a4f311c"
tested = true

[entities]
hostile = []
neutral = []
passive = []
dangerous = []

[[dangerous_nodes]]
name = "default:torch"
hazards = ["damage"]
damage = 1
when = "the server sets `armor_fire_protect_torch`"

[[dangerous_nodes]]
name = "default:torch_wall"
hazards = ["damage"]
damage = 1
when = "the server sets `armor_fire_protect_torch`"

[[dangerous_nodes]]
name = "default:torch_ceiling"
hazards = ["damage"]
damage = 1
when = "the server sets `armor_fire_protect_torch`"
+++

# 3D Armor

Armor a player wears and others see, which Ferris Luanti reads and changes (`Client::armor`).

Its only entity is the armor on an armor stand (`3d_armor_stand:armor_entity`), which hurts no one. Its fire protection setting can make Minetest Game's torches hurt, 1 a second, when the server sets `armor_fire_protect_torch`, so that fire-resistant armor has something to resist.
