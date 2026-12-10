# Luanti Test Server

Throwaway Luanti 5.18.0 servers for Ferris Luanti's integration tests, separate from any real server. The main one has a flat, bare world (stone up to height 8, nothing on it, set in `minetest.conf`), `minetest_game` and the test-only mod in `mods/ferris_test`, is not announced, and is published on `127.0.0.1:30010/udp` only. The `survival` one (`minetest-survival.conf`, `127.0.0.1:30011/udp`) is the same but with damage on and creative mode off. The `generated` one (`minetest-generated.conf`, `127.0.0.1:30017/udp`) is also in survival, but its world is made the usual way, by Luanti's default map generator (v7), with hills, water, caves, ores and trees.

## One-time setup

Fetch the game (the server image does not include one). From this folder:

```sh
git clone --depth 1 https://github.com/luanti-org/minetest_game games/minetest_game
```

For the viewer's armor and ender chest checks there are two more games to fetch, each from [ContentDB](https://content.luanti.org/), unpacked from this folder:

| Package | Release | Unpack into |
|---|---|---|
| `stu/3d_armor` | 37711 | `extra-mods/` |
| `MeseCraft/void_chest` | 12862 | `extra-mods/` |
| `ryvnf/mineclonia` | 39595 | `games/` |

```sh
curl -L -o /tmp/3d_armor.zip https://content.luanti.org/packages/stu/3d_armor/releases/37711/download/
unzip /tmp/3d_armor.zip -d extra-mods
```

Neither folder is committed.

## Use

```sh
docker compose up -d        # start
docker compose logs -f      # watch it
docker compose down         # stop
```

The world is kept in memory, so stopping the server resets it.

## The viewer's servers

Two more start only when named: `extras` (`127.0.0.1:30012/udp`), the creative one with `extra-mods/` added, and `mineclonia` (`127.0.0.1:30013/udp`), Mineclonia in survival.

```sh
docker compose up -d extras mineclonia
docker compose --profile viewer down
```

## Older servers

`docker-compose.versions.yml` runs one server for each release from 5.10.0 to 5.17.0, release 5.NN on `127.0.0.1:301NN/udp`, with the same game and test mod. `LUANTI_CONF` picks their settings:

```sh
docker compose -f docker-compose.versions.yml up -d                                      # flat, creative
LUANTI_CONF=minetest-survival.conf docker compose -f docker-compose.versions.yml up -d   # survival
LUANTI_CONF=minetest-generated.conf docker compose -f docker-compose.versions.yml up -d  # generated
docker compose -f docker-compose.versions.yml down
```

Run the tests below against one of them by setting its address, for example `FERRIS_LUANTI_TEST_SERVER=127.0.0.1:30110` for 5.10.0.

## The test mod

`mods/ferris_test` gives the tests what the game lacks. Its commands need no privilege, so it must never be loaded on a server with real players.

- `/ft_arena` builds (or rebuilds) the arena at `(-200, 8, -200)`: a pool three deep, a column of stone with ladders, patches of ice, bouncy, no-jump and no-descend floor, a ledge one node high, and a node that hurts. The tests know the positions.
- `/ft_attach` seats you on a new object, `/ft_move_seat` moves it three nodes east and `/ft_detach` lets you go.
- `/ft_kick reconnect|stay` kicks you, with or without asking your client to
  reconnect.
- `/ft_model spawn|dress|faster|stop|remove` makes a model with a child
  attached to it and changes its texture modifier, sprite, a bone and its
  animation tracks.
- `/ft_hurt N` takes N health points from you.
- `/ft_target` puts a target to punch or right-click by you.
- `/ft_hotbar N` sets how many slots your hotbar has.
- `/ft_inventory N` puts that much dirt in a detached inventory of yours, `ferris_test_<name>`, and `/ft_inventory remove` removes it.
- `/ft_movement_privs grant` gives you `fly`, `fast` and `noclip`, and `/ft_movement_privs revoke` takes them away.
- `/ft_physics fast` doubles your speed and allows the sneak glitch, and `/ft_physics reset` undoes that.
- `/ft_controls` says which keys the server sees you hold, as the number `get_player_control_bits` gives.
- `/ft_world` reports the map generator and the map seed.
- `/ft_find_node <node> [<radius> [<lowest y>]]` makes the map under you, at most `radius` away (48 by default) and down to `lowest y` (-192), and reports the nearest node of that kind that has room to stand within a few nodes, and that place.
- `/ft_buried <node> <depth> [carve]` makes the map up to 160 nodes around you, between y -400 and -40, and reports the nearest node of that kind with at least `depth` solid nodes (plus two) straight above it, and the top of that rock. With `carve`, it clears the top node and the one over it, so a player can stand in the top and dig down. The mining-sight tests use it.

## Tests

Integration tests are opt-in and need this server running. Run them one at a time:

```sh
cargo test -p ferris-luanti-session --test server -- --ignored --test-threads=1
cargo test -p ferris-luanti-session --test survival -- --ignored --test-threads=1
cargo test -p ferris-luanti-session --test generated -- --ignored --test-threads=1
cargo test -p ferris-luanti-storage --test generated -- --ignored --test-threads=1
cargo test -p ferris-luanti-bindings --test server -- --ignored
```

Set `FERRIS_LUANTI_TEST_SERVER` to use a different address (default `127.0.0.1:30010`), `FERRIS_LUANTI_SURVIVAL_SERVER` for the survival one (default `127.0.0.1:30011`), and `FERRIS_LUANTI_GENERATED_SERVER` for the generated one (default `127.0.0.1:30017`).

### Places in the generated world

The generated world has a fixed seed, and its tests start from places found in a survey of it: hills that rise above water, water beside flat ground, and a forest. Before using one, a test asks `/ft_world` whether the world is still the one surveyed, then looks to see the place still has what it should. If either check fails (another seed, another map generator, or a newer `minetest_game` that makes the land differently), the tests search outward from spawn and keep what they find in `target/tmp/generated-world-places.txt`, which later runs use first. Delete that file to search again. A search takes a few minutes. The tests dig as they go (trunks and dirt in the forest, coal in a cave), so each run finds a little less near the places; restarting the server undoes that.

To look at the map, a test floats above the hills and looks straight down: past the nearest few blocks, the server sends only what is in the player's sight, and nothing hidden behind solid ground.
