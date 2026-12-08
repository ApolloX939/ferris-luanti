# Skyblock: Zero Test Server

A throwaway Luanti 5.18.0 server running [Skyblock: Zero](https://codeberg.org/skyblock_zero/skyblock_zero), for Ferris Luanti's checks against it. The game is downloaded here and not committed: it is large (about 80 MB) and licensed GPL-3 and others (see its `COPYRIGHT.md`).

The server listens on `127.0.0.1:30020/udp` only, does not announce itself, and keeps its world in memory, so stopping it resets it. New accounts have `give`, `teleport` and `bring` (see `minetest.conf`), so `/giveme` works.

## One-time setup

From this folder:

```sh
git clone --depth 1 https://codeberg.org/skyblock_zero/skyblock_zero.git games/skyblock_zero
```

The tests last passed with commit `9ec6759`.

## Use

```sh
docker compose up -d     # start; the game takes half a minute or so to load
docker compose logs -f   # watch it
docker compose down      # stop
```

```sh
cargo test -p ferris-luanti-session --test skyblock -- --ignored --test-threads=1
```

Set `FERRIS_LUANTI_SKYBLOCK_SERVER` to use a different address.
