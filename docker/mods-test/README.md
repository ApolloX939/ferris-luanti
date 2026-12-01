# Mod Test Servers

Throwaway Luanti 5.18.0 servers for Ferris Luanti's tests against mods that are not part of `minetest_game`. The mods are downloaded here and not committed, since their licenses vary.

| Service | Port | Game and mods |
|---|---|---|
| `unified-inventory` | `127.0.0.1:30012/udp` | `minetest_game`, `unified_inventory`, `unified_inventory_plus`, `fakelib`, in survival |

## One-time setup

First do the setup of [the main test server](../luanti-test/README.md), whose game, settings and test mod are used here. Then, from this folder:

```sh
git clone --depth 1 https://github.com/minetest-mods/unified_inventory mods/unified_inventory
git clone --depth 1 https://github.com/mt-mods/unified_inventory_plus mods/unified_inventory_plus
git clone --depth 1 https://github.com/OgelGames/fakelib mods/fakelib
```

The tests last passed with commits `3679deb`, `836ebf5` and `562dc35`.

## Use

```sh
docker compose up -d    # start
docker compose down     # stop, which resets the world
```

```sh
cargo test -p ferris-luanti-session --test unified_inventory -- --ignored --test-threads=1
```

The test that stores a looked-up recipe is with the storage crate:

```sh
cargo test -p ferris-luanti-storage --test recorder live_a_recipe -- --ignored
```

Set `FERRIS_LUANTI_UNIFIED_INVENTORY_SERVER` to use a different address.
