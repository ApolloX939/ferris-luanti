# Games and mods

What Ferris Luanti knows about the games and mods a bot may meet: which entities attack, which leave a player alone, and which nodes hurt. One file for each game in [`games/`](games/) and each mod in [`mods/`](mods/).

Each file is for people and for programs. The part a program reads is the TOML front matter at the top, between `+++` lines. The prose after it explains the lists and what they leave out.

Everything here was read from the game's or mod's source, at the commit the file names. A newer version may differ.

## Games

| Game | Test server | File |
|---|---|---|
| Minetest Game | `docker/luanti-test` | [minetest_game](games/minetest_game.md) |
| Skyblock: Zero | `docker/skyblock-test` | [skyblock_zero](games/skyblock_zero.md) |
| Mineclonia | none yet | [mineclonia](games/mineclonia.md) |

## Mods

| Mod | Test server | File |
|---|---|---|
| sfinv | `docker/luanti-test` (in Minetest Game) | [sfinv](mods/sfinv.md) |
| unified_inventory | `docker/mods-test` | [unified_inventory](mods/unified_inventory.md) |
| unified_inventory_plus | `docker/mods-test` | [unified_inventory_plus](mods/unified_inventory_plus.md) |
| i3 | `docker/mods-test` | [i3](mods/i3.md) |
| 3d_armor | `docker/mods-test` | [3d_armor](mods/3d_armor.md) |
| sbz_armor | none (in Skyblock: Zero) | [sbz_armor](mods/sbz_armor.md) |
| technic | none yet | [technic](mods/technic.md) |
| techage | none yet | [techage](mods/techage.md) |
| logistica | none yet | [logistica](mods/logistica.md) |

## The front matter

```toml
kind = "game"           # "game" or "mod"
id = "mineclonia"       # the technical name: the game's folder, or the mod's
name = "Mineclonia"     # the name people know it by
source = "https://codeberg.org/mineclonia/mineclonia"
commit = "a7cfd9e"      # the commit the lists were read from
tested = false          # whether Ferris Luanti has a test server for it

[entities]
# Registered entity names, as a server sends them for an object.
hostile = ["mobs_mc:zombie"]   # attack a player on sight
neutral = ["mobs_mc:wolf"]     # attack only when provoked, or in some conditions
passive = ["mobs_mc:cow"]      # never attack a player
dangerous = []                 # not creatures, but they hurt: projectiles, bombs, turrets

[[dangerous_nodes]]
name = "mcl_core:lava_source"  # a node name, or `group` for every node of a group
hazards = ["damage", "drowning"]
damage = 8                     # health points a second, when the node says
when = ""                      # a condition, if the hazard depends on one
```

- Every key under `[entities]` is there, even when its list is empty, so that an empty list means "none" and not "not looked at".
- `hazards` are: `damage` (the node hurts while a player is in it), `drowning` (no air in it), `contact` (it hurts a player who touches or walks through it, from the mod's code), `radiation` (it hurts from a distance), `explodes`, and `freezing`.
- A node's own `damage_per_second` and `drowning` also come with the node definitions a server sends, which Ferris Luanti already reads (`Session::hazard_at`). The lists here also hold what the definitions do not say: damage dealt from a mod's code, radiation, and explosions.
- A condition is only described in `when`, as text. Conditions on entities (a spider that is only hostile in the dark) are in the prose.

## Adding or updating a file

Read the source at a commit and write that commit down. For mobs, go by what the mob's code does, not by its documentation: Mineclonia's mob API documents `passive` and `retaliates`, but its mobs no longer use them and decide in their targeting rules instead.
