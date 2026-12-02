+++
kind = "game"
id = "skyblock_zero"
name = "Skyblock: Zero"
source = "https://codeberg.org/skyblock_zero/skyblock_zero"
commit = "9ec6759"
tested = true

[entities]
hostile = []
neutral = []
passive = []
dangerous = [
    "sbz_power:turret_entity",
    "sbz_asteroids:asteroid",
    "sbz_meteorites:meteorite",
    "sbz_resources:bomb_entity",
    "sbz_resources:bomb_stick_entity",
    "sbz_resources:fission_bomb_entity",
]

[[dangerous_nodes]]
name = "sbz_planets:dead_core"
hazards = ["damage"]
damage = 20

[[dangerous_nodes]]
name = "sbz_abyss:deep_stone"
hazards = ["damage"]
damage = 5

[[dangerous_nodes]]
name = "sbz_bio:fire"
hazards = ["damage"]
damage = 4

[[dangerous_nodes]]
name = "sbz_chem:iron_fluid_source"
hazards = ["damage"]
damage = 5

[[dangerous_nodes]]
name = "sbz_chem:iron_fluid_flowing"
hazards = ["damage"]
damage = 3

[[dangerous_nodes]]
name = "sbz_chem:copper_fluid_source"
hazards = ["damage"]
damage = 5

[[dangerous_nodes]]
name = "sbz_chem:copper_fluid_flowing"
hazards = ["damage"]
damage = 3

[[dangerous_nodes]]
name = "sbz_chem:aluminum_fluid_source"
hazards = ["damage"]
damage = 5

[[dangerous_nodes]]
name = "sbz_chem:aluminum_fluid_flowing"
hazards = ["damage"]
damage = 3

[[dangerous_nodes]]
name = "sbz_chem:tin_fluid_source"
hazards = ["damage"]
damage = 5

[[dangerous_nodes]]
name = "sbz_chem:tin_fluid_flowing"
hazards = ["damage"]
damage = 3

[[dangerous_nodes]]
name = "sbz_chem:nickel_fluid_source"
hazards = ["damage"]
damage = 5

[[dangerous_nodes]]
name = "sbz_chem:nickel_fluid_flowing"
hazards = ["damage"]
damage = 3

[[dangerous_nodes]]
name = "sbz_chem:lithium_thorium_tetrafluoride_fluid_source"
hazards = ["damage"]
damage = 5

[[dangerous_nodes]]
name = "sbz_chem:lithium_thorium_tetrafluoride_fluid_flowing"
hazards = ["damage"]
damage = 3

[[dangerous_nodes]]
name = "sbz_chem:radioactive_water"
hazards = ["drowning", "radiation"]

[[dangerous_nodes]]
name = "sbz_resources:water_source"
hazards = ["drowning"]

[[dangerous_nodes]]
name = "sbz_resources:water_flowing"
hazards = ["drowning"]

[[dangerous_nodes]]
name = "sbz_planets:water_source_nofall"
hazards = ["drowning"]

[[dangerous_nodes]]
group = "radioactive"
hazards = ["radiation"]

[[dangerous_nodes]]
group = "weak_radioactive"
hazards = ["radiation"]

[[dangerous_nodes]]
name = "sbz_bio:razorgrass_1"
hazards = ["contact"]
when = "a player inside it; every growth stage, `sbz_bio:razorgrass_<n>`"

[[dangerous_nodes]]
name = "sbz_bio:shockshroom_1"
hazards = ["contact"]
when = "a player inside it; every growth stage, `sbz_bio:shockshroom_<n>`"
+++

# Skyblock: Zero

A skyblock game: the player starts on a small platform in the void and builds out from it. It runs on the Skyblock test server.

## Entities

There are no creatures. What can hurt a player is machinery, weapons and things that fall:

- **Turrets** (`sbz_power:turret_entity`) shoot at players their owner sets them to target: every player but the owner, or, in a protected area, every player who cannot build there. They may also target asteroids.
- **Asteroids** (`sbz_asteroids:asteroid`, and the same under its old name `sbz_meteorites:meteorite`) explode when they hit something.
- **Bombs** (`sbz_resources:bomb_entity`, `bomb_stick_entity` and the much larger `fission_bomb_entity`) are thrown and explode where they land.

An explosion also throws things back, and hurts only what has a line of sight to it. Reactors explode too: a fission reactor (`sbz_chem`) that runs out of water, unless it burns thorium, and the emittrium reactor.

## Dangerous nodes

- **The dead core** of a planet hurts 20 a second, **deep stone** in the abyss 5, and **fire** 4.
- **Molten metal and salt** (iron, copper, aluminum, tin and nickel, and the reactor's lithium thorium tetrafluoride) hurt 5 a second where they pool and 3 where they flow. The game deals this damage itself, once a second, to a player standing in them.
- **Radioactive nodes** (the groups `radioactive` and `weak_radioactive`, a hundred times weaker) hurt from a distance, as technic's do. Radioactive water is weakly radioactive, and drowns.
- **Water** drowns.
- **Razorgrass** cuts and poisons a player inside it, and **shockshrooms** shock one, which hurts 8 if the player is wet.
- Partial blocks (slabs and stairs) of a damaging node hurt as the node does.

The game's inventory is its own; see [the test server's README](../../docker/skyblock-test/README.md), and [sbz_armor](../mods/sbz_armor.md) for its armor.
