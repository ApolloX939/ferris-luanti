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

## One-time setup

First do the setup of [the main test server](../luanti-test/README.md), whose game, settings and test mod are used here. Then, from this folder:

```sh
git clone --depth 1 https://github.com/minetest-mods/unified_inventory mods/unified_inventory
git clone --depth 1 https://github.com/mt-mods/unified_inventory_plus mods/unified_inventory_plus
git clone --depth 1 https://github.com/OgelGames/fakelib mods/fakelib
git clone --depth 1 https://github.com/minetest-mods/3d_armor mods/3d_armor
git clone --depth 1 https://github.com/minetest-mods/i3 mods/i3
git clone --depth 1 https://github.com/ZenonSeth/logistica mods/logistica
```

The tests last passed with commits `3679deb`, `836ebf5` and `562dc35` (the `unified_inventory` ones) `a4f311c` (`3d_armor`) `9437545` (`i3`) and `39bcf68` (`logistica`).

On the `logistica` server, the test mod's `/ft_logistica` builds a new small network each time it is called, further along, owned by whoever called it, and reports its corner (see the command in `mods/ferris_test/init.lua` for what is where). Each comes with a Wireless Upgrader beside it, off the network. `/ft_logistica many` adds a second supplier chest and puts 60 more kinds of item in the two, so an access point lists two pages. `/ft_logistica furnace` puts a furnace behind the requester in place of the chest. `/ft_logistica pad` gives you a wireless access pad with 250 range, as one round in a Wireless Upgrader would. They can go together.

It places the controller last, so the network forms around the machines. Logistica starts a mass storage's timer, which pulls the items its slots demand from suppliers, only when a network forms around it: a mass storage placed into a network already there never pulls its demand. The one test that builds its own network, from the player's inventory, does the same, at x -170 beside them.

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
```

The test that stores a looked-up recipe is with the storage crate:

```sh
cargo test -p ferris-luanti-storage --test recorder live_a_recipe -- --ignored
```

Set `FERRIS_LUANTI_UNIFIED_INVENTORY_SERVER`, `FERRIS_LUANTI_ARMOR_SERVER`, `FERRIS_LUANTI_ARMOR_UI_SERVER`, `FERRIS_LUANTI_I3_SERVER`, `FERRIS_LUANTI_I3_ARMOR_SERVER` or `FERRIS_LUANTI_LOGISTICA_SERVER` to use a different address.
