+++
kind = "game"
id = "mineclonia"
name = "Mineclonia"
source = "https://codeberg.org/mineclonia/mineclonia"
commit = "a7cfd9e"
tested = false

[entities]
hostile = [
    "mobs_mc:baby_drowned",
    "mobs_mc:baby_hoglin",
    "mobs_mc:baby_husk",
    "mobs_mc:baby_zoglin",
    "mobs_mc:baby_zombie",
    "mobs_mc:blaze",
    "mobs_mc:cave_spider",
    "mobs_mc:creeper",
    "mobs_mc:creeper_charged",
    "mobs_mc:drowned",
    "mobs_mc:enderdragon",
    "mobs_mc:endermite",
    "mobs_mc:evoker",
    "mobs_mc:ghast",
    "mobs_mc:guardian",
    "mobs_mc:guardian_elder",
    "mobs_mc:hoglin",
    "mobs_mc:husk",
    "mobs_mc:illusioner",
    "mobs_mc:killer_bunny",
    "mobs_mc:magma_cube_big",
    "mobs_mc:magma_cube_small",
    "mobs_mc:magma_cube_tiny",
    "mobs_mc:piglin",
    "mobs_mc:piglin_brute",
    "mobs_mc:pillager",
    "mobs_mc:pufferfish",
    "mobs_mc:ravager",
    "mobs_mc:shulker",
    "mobs_mc:silverfish",
    "mobs_mc:skeleton",
    "mobs_mc:slime_big",
    "mobs_mc:slime_small",
    "mobs_mc:spider",
    "mobs_mc:stray",
    "mobs_mc:vex",
    "mobs_mc:villager_zombie",
    "mobs_mc:vindicator",
    "mobs_mc:witch",
    "mobs_mc:wither",
    "mobs_mc:witherskeleton",
    "mobs_mc:zoglin",
    "mobs_mc:zombie",
]
neutral = [
    "mobs_mc:baby_pigman",
    "mobs_mc:dog",
    "mobs_mc:dolphin",
    "mobs_mc:enderman",
    "mobs_mc:iron_golem",
    "mobs_mc:llama",
    "mobs_mc:pigman",
    "mobs_mc:polar_bear",
    "mobs_mc:trader_llama",
    "mobs_mc:wolf",
    "mobs_mc:zombified_piglin",
]
passive = [
    "mobs_mc:axolotl",
    "mobs_mc:baby_strider",
    "mobs_mc:bat",
    "mobs_mc:cat",
    "mobs_mc:chicken",
    "mobs_mc:cod",
    "mobs_mc:cow",
    "mobs_mc:donkey",
    "mobs_mc:glow_squid",
    "mobs_mc:horse",
    "mobs_mc:mooshroom",
    "mobs_mc:mule",
    "mobs_mc:ocelot",
    "mobs_mc:parrot",
    "mobs_mc:pig",
    "mobs_mc:rabbit",
    "mobs_mc:salmon",
    "mobs_mc:sheep",
    "mobs_mc:skeleton_horse",
    "mobs_mc:slime_tiny",
    "mobs_mc:snowman",
    "mobs_mc:squid",
    "mobs_mc:strider",
    "mobs_mc:tropical_fish",
    "mobs_mc:villager",
    "mobs_mc:wandering_trader",
    "mobs_mc:zombie_horse",
]
dangerous = []

[[dangerous_nodes]]
name = "mcl_core:lava_source"
hazards = ["damage", "drowning"]
damage = 8

[[dangerous_nodes]]
name = "mcl_core:lava_flowing"
hazards = ["damage", "drowning"]
damage = 8

[[dangerous_nodes]]
name = "mcl_core:water_source"
hazards = ["drowning"]

[[dangerous_nodes]]
name = "mcl_core:water_flowing"
hazards = ["drowning"]

[[dangerous_nodes]]
name = "mcl_core:realm_barrier"
hazards = ["damage"]
damage = 8

[[dangerous_nodes]]
name = "mcl_fire:fire"
hazards = ["damage"]
damage = 1

[[dangerous_nodes]]
name = "mcl_fire:eternal_fire"
hazards = ["damage"]
damage = 1

[[dangerous_nodes]]
name = "mcl_blackstone:soul_fire"
hazards = ["damage"]
damage = 2

[[dangerous_nodes]]
name = "mcl_campfires:campfire_lit"
hazards = ["damage"]
damage = 2

[[dangerous_nodes]]
name = "mcl_campfires:soul_campfire_lit"
hazards = ["damage"]
damage = 4

[[dangerous_nodes]]
name = "mcl_nether:magma"
hazards = ["contact"]
when = "standing on it"

[[dangerous_nodes]]
name = "mcl_core:cactus"
hazards = ["contact"]

[[dangerous_nodes]]
group = "sweet_berry_thorny"
hazards = ["contact"]
when = "moving through it"

[[dangerous_nodes]]
name = "mcl_flowers:wither_rose"
hazards = ["contact"]

[[dangerous_nodes]]
name = "mcl_powder_snow:powder_snow"
hazards = ["freezing"]
when = "not wearing leather armor"

[[dangerous_nodes]]
name = "mcl_tnt:tnt"
hazards = ["explodes"]
when = "lit"
+++

# Mineclonia

A survival game in the style of Minecraft. It has many mobs, so it is the one where knowing in advance what attacks matters most. There is no test server for it yet.

## Entities

Sorted by the targeting rules in each mob's code (`_targeting_rules` in `mods/ENTITIES/mobs_mc`), followed through the definitions mobs take from others: a mob is **hostile** if a rule picks players on sight, **neutral** if it only fights back or attacks under some condition, and **passive** if it never targets a player. The mob API's `passive` and `retaliates` fields are not used by today's mobs.

What the lists do not show:

- **Spiders** and **cave spiders** are hostile in the dark only; in the light they attack only when attacked.
- **Piglins** leave alone a player who wears gold. **Slimes and magma cubes** notice a player only within 4 nodes up or down.
- **Pillagers, vindicators, evokers and illusioners** attack any player they see, as raiders do.
- **The wither** attacks everything that is not undead. **The ender dragon** has its own flight code rather than targeting rules, and hurts players it flies into.
- **The pufferfish** targets nothing, but hurts and poisons what is near it once it puffs up, so it is listed as hostile.
- **Neutral** ones: an **enderman** attacks a player who looks straight at it without a carved pumpkin on, a **polar bear** one near its cub, an **iron golem** one with a bad name among villagers, a **wolf** or **dog** (a tamed wolf) one that attacks it or its owner, and a **llama** spits back. **Zombified piglins** and **dolphins** only fight back. `mobs_mc:pigman` and `baby_pigman` are old names that turn into zombified piglins as soon as they load.
- **Tiny slimes** target players but do no damage, so they are listed as passive.
- **No mob attacks** a player on peaceful difficulty, or one in creative mode.

## Dangerous nodes

- **Lava** hurts 8 a second and drowns; **water** drowns.
- **Fire** hurts 1 a second, **soul fire** 2, a **lit campfire** 2 and a lit soul campfire 4. The **realm barrier**, the layer between the Overworld and the End, hurts 8.
- **Magma blocks** hurt a player standing on them, **cacti** one touching them, **sweet berry bushes** one moving through them, and **wither roses** wither one touching them.
- **Powder snow** freezes a player in it who wears no leather armor.
- **TNT** explodes when lit, and **pointed dripstone** hurts what it falls on.
- Breaking a **beehive** or **bee nest** without a lit campfire below it gets the player stung.
