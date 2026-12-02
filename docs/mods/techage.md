+++
kind = "mod"
id = "techage"
name = "Techage"
source = "https://github.com/joe7575/techage_modpack"
commit = "de4c1a5"
tested = false

[entities]
hostile = []
neutral = []
passive = []
dangerous = []

[[dangerous_nodes]]
name = "techage:flame1"
hazards = ["damage"]
damage = 5

[[dangerous_nodes]]
name = "techage:flame2"
hazards = ["damage"]
damage = 6

[[dangerous_nodes]]
name = "techage:flame3"
hazards = ["damage"]
damage = 7

[[dangerous_nodes]]
name = "techage:flame4"
hazards = ["damage"]
damage = 8

[[dangerous_nodes]]
name = "techage:flame5"
hazards = ["damage"]
damage = 9

[[dangerous_nodes]]
name = "techage:flame6"
hazards = ["damage"]
damage = 10

[[dangerous_nodes]]
name = "techage:flame7"
hazards = ["damage"]
damage = 11

[[dangerous_nodes]]
name = "techage:oil_source"
hazards = ["drowning"]

[[dangerous_nodes]]
name = "techage:oil_flowing"
hazards = ["drowning"]
+++

# Techage

Machines through the ages, from coal burners to oil and beyond; read from the modpack. Its entities (markers, item and rope visuals, a laser) show how machines work and hurt no one.

## Dangerous nodes

- **Coal burner flames** (`techage:flame1` to `techage:flame7`, from the bottom up) hurt 5 to 11 a second.
- **Oil** drowns.

It also hurts a player who sends more commands to its machines in a minute than the server allows (`techage_command_limit`, 1200 by default): 5 each time, more against armor.
