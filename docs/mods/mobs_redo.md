+++
kind = "mod"
id = "mobs"
name = "Mobs Redo API"
source = "https://codeberg.org/tenplus1/mobs_redo"
commit = "4ec0065"
tested = false

[entities]
hostile = []
neutral = []
passive = []
dangerous = []
+++

# Mobs Redo

A library other mods build their mobs with (its technical name is `mobs`). It has no mobs of its own. Many mods on ContentDB use it: each one that adds mobs has a file here, listed in the [README](../README.md), sorted by the rules below.

## How a mobs_redo mob decides to attack

Once a second, every mob looks for a target, whatever its `type`, unless it is `passive`. In that look it skips a player who is its owner, a player with the `peaceful_player` privilege (or every player, when the server sets `enable_peaceful_player`), and one made invisible by the `invisibility` mod. A mob that is not a monster and is tamed skips every player. Of the players left, it picks the nearest it can see within its `view_range`.

So the lists sort mobs like this:

- **hostile**: not `passive`, `attack_players` not false (it is true unless the mob says otherwise), `specific_attack` (when set) includes `"player"`, and an `attack_type` that hurts: `dogfight` (melee), `shoot`, `dogshoot` or `explode`.
- **neutral**: it has such an attack but only uses it on a player who hits it, or attacks on sight only rarely (see below), or only attacks certain other mobs.
- **passive**: `passive`, or no attack that hurts, or an attack that does no damage.

A mob's `type` ("animal", "monster", "npc") does not decide whether it attacks: an "animal" with an attack and no `attack_players = false` attacks players on sight like a monster. Readmes often describe such animals as "defending themselves"; the lists go by the code.

What the lists do not show, for every mobs_redo mob:

- **Rare attackers**: `attack_chance` is the chance, out of 100, that a mob skips its once-a-second look. Mobs with 90 or more look in at most a tenth of seconds, so they are listed as neutral, and their file says how rarely they look. A mob with 100 never looks, and only fights back.
- **Fighting back**: a mob that is not `passive` and not a baby attacks whoever hits it, unless that is its owner. With `group_attack`, mobs of its kind nearby join in.
- **Tamed and owned mobs**: a mob that is not a monster, placed from a spawn egg, is tamed and owned by the player who placed it, unless they sneaked while placing it. Tamed mobs that are not monsters never pick a player as a target, but still fight back.
- **Night only**: a mob with `docile_by_day` attacks on sight only at night.
- **Monsters and settings**: the server setting `only_peaceful_mobs` stops monsters from spawning; `mobs_griefing` lets mobs dig and break nodes. With damage off (`enable_damage = false`), no mob looks for players.
- **Custom code**: a mob's own code can change all this. Each file says where it does.

## Mods that use it but add no mobs

These need mobs_redo for its items (meat, leather, nets) or its functions, and register no mobs of their own:

- Needing it: [`balrog_sword`](https://content.luanti.org/packages/DragonWrangler/balrog_sword/), [`balrog_sword_mt_5_4`](https://content.luanti.org/packages/DragonWrangler/balrog_sword_mt_5_4/), [`icecream`](https://content.luanti.org/packages/Can202/icecream/), [`leather_armor`](https://content.luanti.org/packages/X17/leather_armor/), [`mob_limiter`](https://content.luanti.org/packages/Neuromancer/mob_limiter/), [`mobs_effects`](https://content.luanti.org/packages/SFENCE/mobs_effects/), [`mtc_burger`](https://content.luanti.org/packages/Can202/mtc_burger/), [`ostereier`](https://content.luanti.org/packages/Ineva/ostereier/), [`raids`](https://content.luanti.org/packages/DragonWrangler/raids/), [`s_weapons`](https://content.luanti.org/packages/Stakbox/s_weapons/), [`time_travel`](https://content.luanti.org/packages/Red_King_Cyclops/time_travel/), [`tkr_nether_public`](https://content.luanti.org/packages/DragonWrangler/tkr_nether_public/), [`too_many_tnt`](https://content.luanti.org/packages/SkyBuilder1717/too_many_tnt/).
  - `raids` sends waves of `mobs_monster` and `mobs_balrog` mobs at players; `time_travel` spawns the dinosaurs of `paleotest`, another mod.
- Able to use it: [`3d_armor_gloves_ae`](https://content.luanti.org/packages/BryanGruik15/3d_armor_gloves_ae/), [`accesories3d`](https://content.luanti.org/packages/Giga_M/accesories3d/), [`advanced_fight_lib`](https://content.luanti.org/packages/SFENCE/advanced_fight_lib/), [`armor_expanded`](https://content.luanti.org/packages/Crystalwarrior/armor_expanded/), [`asuna`](https://content.luanti.org/packages/EmptyStar/asuna/), [`axistools`](https://content.luanti.org/packages/mt-mods/axistools/), [`bbq`](https://content.luanti.org/packages/Grizzly%20Adam/bbq/), [`carriage`](https://content.luanti.org/packages/ronrob-lu/carriage/), [`caverealms`](https://content.luanti.org/packages/Shara/caverealms/), [`cheese`](https://content.luanti.org/packages/Annalysa/cheese/), [`cucina_vegana`](https://content.luanti.org/packages/Clyde/cucina_vegana/), [`dreambuilder_game`](https://content.luanti.org/packages/mt-mods/dreambuilder_game/), [`elepower`](https://content.luanti.org/packages/IcyDiamond/elepower/), [`epic`](https://content.luanti.org/packages/BuckarooBanzay/epic/), [`equippable_accessories`](https://content.luanti.org/packages/davidthecreator/equippable_accessories/), [`gear_up`](https://content.luanti.org/packages/random-wizard/gear_up/), [`haunteds_foods`](https://content.luanti.org/packages/Haunted/haunteds_foods/), [`hbhunger`](https://content.luanti.org/packages/Wuzzy/hbhunger/), [`jelys_pizzaria`](https://content.luanti.org/packages/Extex/jelys_pizzaria/), [`lategame_amulets`](https://content.luanti.org/packages/Comet712/lategame_amulets/), [`lavastuff`](https://content.luanti.org/packages/Lone_Wolf/lavastuff/), [`lib_mount`](https://content.luanti.org/packages/Panquesito7/lib_mount/), [`listitems`](https://content.luanti.org/packages/AntumDeluge/listitems/), [`livingdesert`](https://content.luanti.org/packages/Liil/livingdesert/), [`lwcomponents_spawners`](https://content.luanti.org/packages/mt-mods/lwcomponents_spawners/), [`magicalities`](https://content.luanti.org/packages/IcyDiamond/magicalities/), [`mob_biome_mapper`](https://content.luanti.org/packages/Neuromancer/mob_biome_mapper/), [`mob_biomedb_mapper`](https://content.luanti.org/packages/Neuromancer/mob_biomedb_mapper/), [`mobf_trader`](https://content.luanti.org/packages/Sokomine/mobf_trader/), [`mobkit_sapien`](https://content.luanti.org/packages/nurd3/mobkit_sapien/), [`moreinfo`](https://content.luanti.org/packages/nixnoxus/moreinfo/), [`myprogress`](https://content.luanti.org/packages/Don/myprogress/), [`nonsensical_skyblock`](https://content.luanti.org/packages/Kimapr/nonsensical_skyblock/), [`projectile`](https://content.luanti.org/packages/Noodlemire/projectile/), [`pumpkin_pies`](https://content.luanti.org/packages/spicemines/pumpkin_pies/), [`ragdoll`](https://content.luanti.org/packages/epCode/ragdoll/), [`randungeon`](https://content.luanti.org/packages/Phii/randungeon/), [`sandwiches`](https://content.luanti.org/packages/Annalysa/sandwiches/), [`sling`](https://content.luanti.org/packages/texmex/sling/), [`sns`](https://content.luanti.org/packages/margo/sns/), [`stoneage_pack`](https://content.luanti.org/packages/csirolli/stoneage_pack/), [`towny`](https://content.luanti.org/packages/livphi/towny/), [`uraniumstuff`](https://content.luanti.org/packages/Epoxum/uraniumstuff/), [`vegan_food`](https://content.luanti.org/packages/daenvil/vegan_food/), [`whinny`](https://content.luanti.org/packages/AntumDeluge/whinny/), [`wrench`](https://content.luanti.org/packages/mt-mods/wrench/), [`yl_speak_up`](https://content.luanti.org/packages/Sokomine/yl_speak_up/).

`basic_parasite` needs mobs_redo too, but makes its own entities without it; it has [a file](basic_parasite.md) of its own.

The list of mods that use mobs_redo is ContentDB's, as of 2026-12-06.
