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
| technic | `docker/mods-test` | [technic](mods/technic.md) |
| techage | `docker/mods-test` | [techage](mods/techage.md) |
| logistica | `docker/mods-test` | [logistica](mods/logistica.md) |

## Mods with mobs

The mods on ContentDB that add mobs with [mobs_redo](mods/mobs_redo.md) or [creatura](mods/creatura.md), as of 2026-12-06. Those two files explain how their mobs decide to attack, and list the mods that use them but add no mobs. None has a test server yet.

| Mod | Uses | File |
|---|---|---|
| Mobs Redo API (`mobs`) | (the library) | [mobs_redo](mods/mobs_redo.md) |
| Creatura | (the library) | [creatura](mods/creatura.md) |
| Alchemy | mobs_redo | [alchemy](mods/alchemy.md) |
| Alien Material | mobs_redo | [alien_material](mods/alien_material.md) |
| Animalia | creatura | [animalia](mods/animalia.md) |
| Wilhelmines Animal World | mobs_redo | [animalworld](mods/animalworld.md) |
| Dimensionpack | mobs_redo | [apm_dimensionpack](mods/apm_dimensionpack.md) |
| Assets_warehouse | mobs_redo | [assets_warehouse](mods/assets_warehouse.md) |
| Assets_Warehousepart2 | mobs_redo | [assets_warehousepart2](mods/assets_warehousepart2.md) |
| aw_personaje_anthro | mobs_redo | [aw_personaje_anthro](mods/aw_personaje_anthro.md) |
| Evade & Shun:Bacterial | mobs_redo | [bacterial_mod](mods/bacterial_mod.md) |
| HCBP 18_01 Parasite | mobs_redo (own entities) | [basic_parasite](mods/basic_parasite.md) |
| Christmas Decor | mobs_redo | [christmas_decor](mods/christmas_decor.md) |
| the curse of the corngirl | mobs_redo | [corngirl](mods/corngirl.md) |
| TerraContent Corruption | mobs_redo | [corruptionmt](mods/corruptionmt.md) |
| TerraContent Crimson | mobs_redo | [crimsonmt](mods/crimsonmt.md) |
| Dmobs | mobs_redo | [dmobs](mods/dmobs.md) |
| Draconis | creatura | [draconis](mods/draconis.md) |
| Doctor Who Tardis | mobs_redo | [drwho_tardis](mods/drwho_tardis.md) |
| Mobs Ethereal Bosses | mobs_redo | [ethereal_bosses](mods/ethereal_bosses.md) |
| Evil Snail | mobs_redo | [evil_snail](mods/evil_snail.md) |
| Flower cow | mobs_redo | [flower_cow](mods/flower_cow.md) |
| Forgotten Monsters (Reworked) | mobs_redo | [forgotten_monsters](mods/forgotten_monsters.md) |
| Garden Army | mobs_redo | [gardenarmy](mods/gardenarmy.md) |
| Goblins | mobs_redo | [goblins](mods/goblins.md) |
| Guinea pig | mobs_redo | [guinea_pig](mods/guinea_pig.md) |
| Mods pack for Hades Revisited | mobs_redo | [hades_extensionmods](mods/hades_extensionmods.md) |
| Hardcore Farming | mobs_redo | [hardcore_farming](mods/hardcore_farming.md) |
| In the Fog | mobs_redo | [in_the_fog](mods/in_the_fog.md) |
| Wilhelmines Living Caves Mobs | mobs_redo | [livingcavesmobs](mods/livingcavesmobs.md) |
| Wilhelmines Living Floatlands | mobs_redo | [livingfloatlands](mods/livingfloatlands.md) |
| Wilhelmines Living Nether | mobs_redo | [livingnether](mods/livingnether.md) |
| Living Slimes | creatura | [livingslimes](mods/livingslimes.md) |
| Louisville Makes Games Appalachia Modpack | creatura | [lmgjam_appalachia](mods/lmgjam_appalachia.md) |
| Maid Companions | mobs_redo | [maid_companions](mods/maid_companions.md) |
| Manny | creatura | [manny](mods/manny.md) |
| Wilhelmines Marinara Mobs | mobs_redo | [marinaramobs](mods/marinaramobs.md) |
| Medieval Combat | mobs_redo | [medival_combat](mods/medival_combat.md) |
| Mob Crab (Beta) | mobs_redo | [mob_crab](mods/mob_crab.md) |
| Mob Horse | mobs_redo | [mob_horse](mods/mob_horse.md) |
| Mob Mese Monster Classic | mobs_redo | [mob_mese_monster_classic](mods/mob_mese_monster_classic.md) |
| Mobs Andes | mobs_redo | [mobs_andes](mods/mobs_andes.md) |
| Mobs Animal | mobs_redo | [mobs_animal](mods/mobs_animal.md) |
| balrog (flux's fork) | mobs_redo | [mobs_balrog](mods/mobs_balrog.md) |
| Mobs Ghost Redo | mobs_redo | [mobs_ghost_redo](mods/mobs_ghost_redo.md) |
| mime (flux's fork) | mobs_redo | [mobs_mime](mods/mobs_mime.md) |
| Mobs Monster | mobs_redo | [mobs_monster](mods/mobs_monster.md) |
| Mobs NPC | mobs_redo | [mobs_npc](mods/mobs_npc.md) |
| Mobs Skeletons | mobs_redo | [mobs_skeletons](mods/mobs_skeletons.md) |
| Sky Mobs | mobs_redo | [mobs_sky](mods/mobs_sky.md) |
| Slimes Redo | mobs_redo | [mobs_slimes](mods/mobs_slimes.md) |
| Mobs Takodachi | mobs_redo | [mobs_takodachi](mods/mobs_takodachi.md) |
| Water Mobs | mobs_redo | [mobs_water](mods/mobs_water.md) |
| Native Villages | mobs_redo | [nativevillages](mods/nativevillages.md) |
| Nether Mobs | mobs_redo | [nether_mobs](mods/nether_mobs.md) |
| NPC you can talk to (in combination with yl_speak_up) | mobs_redo | [npc_talk](mods/npc_talk.md) |
| Not So Simple Mobs | mobs_redo | [nssm](mods/nssm.md) |
| Nssm Extra | mobs_redo | [nssm_extra](mods/nssm_extra.md) |
| Ocular Networks | mobs_redo | [ocular_networks](mods/ocular_networks.md) |
| Wilhelmines People | mobs_redo | [people](mods/people.md) |
| pilzmod | mobs_redo | [pilzmod](mods/pilzmod.md) |
| [Pixel]Animals | mobs_redo | [pixel_animals](mods/pixel_animals.md) |
| lil lizard pal | mobs_redo | [pochie_mod](mods/pochie_mod.md) |
| Shadow Realm | mobs_redo | [shadowrealm](mods/shadowrealm.md) |
| Skeleton | mobs_redo | [skeleton](mods/skeleton.md) |
| Spiradilus | creatura | [spiradilus](mods/spiradilus.md) |
| Stalker | mobs_redo | [stalker](mods/stalker.md) |
| Talkers | mobs_redo | [talkers](mods/talkers.md) |
| TerraContent Base Library | mobs_redo | [terralibmt](mods/terralibmt.md) |
| Throwable Bombs | mobs_redo | [throwable_bombs](mods/throwable_bombs.md) |
| TerraContent Jungle | mobs_redo | [tlib_jungle](mods/tlib_jungle.md) |
| Slimes inspired by TheManaWorld | mobs_redo | [tmw_slimes](mods/tmw_slimes.md) |
| UFO wreck | mobs_redo | [ufowreck](mods/ufowreck.md) |
| Wandering traders | mobs_redo | [wandering_traders](mods/wandering_traders.md) |
| Witches | mobs_redo | [witches](mods/witches.md) |
| Ocean | mobs_redo | [xocean](mods/xocean.md) |
| Zombies4Test ( Reload ) | mobs_redo | [zombies4test](mods/zombies4test.md) |

## The front matter

```toml
kind = "game"           # "game" or "mod"
id = "mineclonia"       # the technical name: the game's folder, or the mod's
name = "Mineclonia"     # the name people know it by
source = "https://codeberg.org/mineclonia/mineclonia"
commit = "a7cfd9e"      # the commit the lists were read from, or "release <n>"
                        # for a mod read from a ContentDB release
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
