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
docker compose up -d     # start; the game takes about 20 seconds to load
docker compose logs -f   # watch it
docker compose down      # stop
```

```sh
cargo test -p ferris-luanti-session --test skyblock -- --ignored --test-threads=1
```

Set `FERRIS_LUANTI_SKYBLOCK_SERVER` to use a different address.

## What its inventory looks like

The inventory is the game's own `sbz_ui` (a fork of `unified_inventory` and `unified_inventory_plus`) built with Flow, so:

- A button the game did not name gets a name from its place in the form, `_#` and a number in hexadecimal (`_#0`, `_#1`, `_#e`), which changes as the form does.
- What stays: the search field `searchbox`, the category buttons `category_<name>`, and, for every button, a `tooltip[name;text]` with what it is (`Crafting Grid`, `Crafting Guide`, `Armor`) and its picture.
- An item in the browser is an `item_image_button` with the item's name in the item field.
- The game's default list is its first category, `most`; the open category's button is drawn larger.
- The words "No recipes" and "No usages" are on buttons, as text in a fixed-width type is.

`Client::sbz_ui()` reads the browser and the guide this way. The last full pass read all 540 listed items: 4493 recipes and usages of 23 kinds, with none unreadable.
