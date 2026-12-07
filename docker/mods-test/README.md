# Mod Test Servers

Throwaway Luanti 5.18.0 servers for Ferris Luanti's tests against mods that are not part of `minetest_game`. The mods are downloaded here and not committed, since their licenses vary.

| Service | Port | Game and mods |
|---|---|---|
| `unified-inventory` | `127.0.0.1:30012/udp` | `minetest_game`, `unified_inventory`, `unified_inventory_plus`, `fakelib`, in survival |
| `armor` | `127.0.0.1:30013/udp` | `minetest_game`, `3d_armor`, in survival |
| `i3` | `127.0.0.1:30015/udp` | `minetest_game`, `i3`, in survival |
| `i3-armor` | `127.0.0.1:30016/udp` | the same with `i3` and `3d_armor` |
| `armor-ui` | `127.0.0.1:30014/udp` | the same with `unified_inventory` and `fakelib`, whose inventory form has its own armor page |
| `logistica` | `127.0.0.1:30018/udp` | `minetest_game`, `logistica`, in survival |
| `technic` | `127.0.0.1:30019/udp` | `minetest_game`, the `technic` modpack, `pipeworks`, `basic_materials`, `xcompat`, `fakelib`, in survival |
| `technic-armor` | `127.0.0.1:30020/udp` | the same with `3d_armor` |
| `techage` | `127.0.0.1:30021/udp` | `minetest_game`, the whole `techage_modpack` (with its own `basic_materials` and `unified_inventory`), `xcompat`, `3d_armor`, in survival |

## One-time setup

First do the setup of [the main test server](../luanti-test/README.md), whose game, settings and test mod are used here. Then, from this folder:

```sh
git clone --depth 1 https://github.com/minetest-mods/unified_inventory mods/unified_inventory
git clone --depth 1 https://github.com/mt-mods/unified_inventory_plus mods/unified_inventory_plus
git clone --depth 1 https://github.com/OgelGames/fakelib mods/fakelib
git clone --depth 1 https://github.com/minetest-mods/3d_armor mods/3d_armor
git clone --depth 1 https://github.com/minetest-mods/i3 mods/i3
git clone --depth 1 https://github.com/ZenonSeth/logistica mods/logistica
git clone --depth 1 https://github.com/mt-mods/technic mods/technic
git clone --depth 1 https://github.com/mt-mods/pipeworks mods/pipeworks
git clone --depth 1 https://github.com/mt-mods/basic_materials mods/basic_materials
git clone --depth 1 https://github.com/mt-mods/xcompat mods/xcompat
git clone https://github.com/joe7575/techage_modpack mods/techage_modpack
```

The tests last passed with commits `3679deb`, `836ebf5` and `562dc35` (the `unified_inventory` ones) `a4f311c` (`3d_armor`) `9437545` (`i3`), `39bcf68` (`logistica`), `403d7b9` (`technic`), `39d1ba0` (`pipeworks`), `e495002` (`basic_materials`), `13abe61` (`xcompat`) and `de4c1a5` (`techage_modpack`).

On the `logistica` server, the test mod's `/ft_logistica` builds a new small network each time it is called, further along, owned by whoever called it, and reports its corner (see the command in `mods/ferris_test/init.lua` for what is where). Each comes with a Wireless Upgrader beside it, off the network. `/ft_logistica many` adds a second supplier chest and puts 60 more kinds of item in the two, so an access point lists two pages. `/ft_logistica furnace` puts a furnace behind the requester in place of the chest. `/ft_logistica pad` gives you a wireless access pad with 250 range, as one round in a Wireless Upgrader would. They can go together.

It places the controller last, so the network forms around the machines. Logistica starts a mass storage's timer, which pulls the items its slots demand from suppliers, only when a network forms around it: a mass storage placed into a network already there never pulls its demand. The one test that builds its own network, from the player's inventory, does the same, at x -170 beside them.

On the `technic` servers, `/ft_technic` builds a new small LV network each time it is called, further along, owned by whoever called it, and reports its corner: a switching station, a generator burning coal, a battery box, a power monitor and the LV machines (grinder, electric furnace, compressor, extractor, alloy furnace) on a line of cable, and a lamp beside it that takes 50 EU (see the command in `mods/ferris_test/init.lua` for what is where). `/ft_technic nofuel` leaves the generator without coal, `/ft_technic charged` starts the battery box with 20000 EU, and `/ft_technic mv` builds it all MV, with no lamp and a centrifuge and a freezer too. They can go together. `/ft_radiation` places a uranium block, further along each time, with lead blocks 2 and 3 nodes from it on its +x side, as high as a player, and reports where the uranium is. `/ft_prospect` builds a slab of stone in the air, further along each time, with a gold block in it 4 nodes under the place it reports for the player to stand, and another on it 2 nodes along +x to point a prospector at. `/ft_chests` builds a row of technic chests, further along each time, owned by whoever called it, and reports its corner: iron, copper, silver, gold and mithril chests along +x, then a locked iron chest; the iron and copper ones hold dirt, sticks and cobble, unsorted. The servers take some 15 seconds to start, loading technic.

On the `techage` server, `/ft_ta_hazards` builds a stone floor in the air, further along each time, with techage's seven flames in a row and an oil source walled in beside them, and reports its corner. `/ft_ta_machines` places a TA2 and a TA3 grinder with no power on a stone floor in the air, owned by whoever called it, and reports where the TA2 one is. `/ft_ta_floor` makes an empty 11 by 11 stone floor in the air to build on and reports its corner; a charcoal pile built there has its lighter at (x+5, y+1, z+5). `/ft_ta_hurry x y z` makes the lit charcoal pile whose lighter is at x y z burn out within a second, instead of after 20 minutes. `/ft_ta_expoints <points>` sets the player's techage experience points, which TA5 blocks such as the teleport blocks ask for when they are paired. `/ft_ta_time <hour>` sets the time of day (solar modules work from 6 to 18, wind turbines from 5 to 9 and 17 to 21), since test players may not use `/time`. `/ft_ta_ocean` makes a sea for a TA4 wind turbine, further along each time, and reports the middle of the stone platform in it (19 by 5, from 6 nodes before it to 12 after it; there is water at y = 0 below everything, for a water inlet at its edge): techage wants water at y = 1 for 20 nodes all round a turbine, and mostly air from y = 2 to 22. The server takes some two minutes to start, loading the modpack. Its `nanobasic` (the BASIC computer) stays off: it needs a native library from luarocks and to be a trusted mod.

Technic's radiation hurts a player only through the `radiation` armor group, which `3d_armor` gives, unless the world's `technic.conf` turns `enable_radiation_protection` off. So it hurts players on `technic-armor`, and none on `technic`.

## Use

```sh
docker compose up -d    # start them all, or name one: docker compose up -d armor
docker compose down     # stop, which resets the world
```

```sh
cargo test -p ferris-luanti-session --test unified_inventory -- --ignored --test-threads=1
```

```sh
cargo test -p ferris-luanti-session --test armor -- --ignored --test-threads=1
cargo test -p ferris-luanti-session --test i3 -- --ignored --test-threads=1
cargo test -p ferris-luanti-session --test logistica -- --ignored --test-threads=1
cargo test -p ferris-luanti-session --test technic -- --ignored --test-threads=1
cargo test -p ferris-luanti-session --test techage -- --ignored --test-threads=1
```

The test that stores a looked-up recipe is with the storage crate:

```sh
cargo test -p ferris-luanti-storage --test recorder live_a_recipe -- --ignored
```

Set `FERRIS_LUANTI_UNIFIED_INVENTORY_SERVER`, `FERRIS_LUANTI_ARMOR_SERVER`, `FERRIS_LUANTI_ARMOR_UI_SERVER`, `FERRIS_LUANTI_I3_SERVER`, `FERRIS_LUANTI_I3_ARMOR_SERVER`, `FERRIS_LUANTI_LOGISTICA_SERVER`, `FERRIS_LUANTI_TECHNIC_SERVER`, `FERRIS_LUANTI_TECHNIC_ARMOR_SERVER` or `FERRIS_LUANTI_TECHAGE_SERVER` to use a different address.
