# Mineclonia Test Server

A throwaway Luanti 5.18.0 server running [Mineclonia](https://codeberg.org/mineclonia/mineclonia), for Ferris Luanti's checks against it. The game is downloaded here and not committed: it is large (about 105 MB) and licensed GPL-3 and others (see its `LEGAL.md`).

The server listens on `127.0.0.1:30012/udp` only, does not announce itself, and keeps its world in memory, so stopping it resets it. New accounts have `give` and `teleport` (see `minetest.conf`), so `/giveme` works. Signs can be edited again after they are written (`mcl_signs_editable`).

## LuaJIT is turned off

With it on, this server crashes with a segmentation fault (exit code 139) some seconds after a player digs a placed node, in what looks like LuaJIT's compiled code. The world mod in `worldmods/no_jit` turns it off, which makes the server slower but steady.

## One-time setup

From this folder:

```sh
git clone --depth 1 https://codeberg.org/mineclonia/mineclonia.git games/mineclonia
```

The tests last passed with commit `bb9aa86`.

## Use

```sh
docker compose up -d     # start; the game takes two minutes or more to load
docker compose logs -f   # watch it
docker compose down      # stop
```

```sh
cargo test -p ferris-luanti-session --test mineclonia -- --ignored --test-threads=1
```

Set `FERRIS_LUANTI_MINECLONIA_SERVER` to use a different address.
