# [Ferris Luanti](README.md) > Protocol

Protocol facts the library relies on, with where each came from. This is a working reference, not a copy of Luanti's documentation.

> Everything here was read from the **Luanti 5.18.0** source (`src/` paths below) unless marked **unverified**. Do not add a fact without a source, and move items out of "Unverified" only after checking them.

> **About the live checks:** this record comes from the alternate source, and the dates and measurements in it are from there. "The library" means this library. On 2026-11-30 its ported server tests (`crates/ferris-luanti-session/tests/server.rs`, 39 tests) passed against the 5.18.0 test server in `docker/luanti-test`, and the SRP vectors regenerated from Luanti's code matched. Checks those do not cover, such as the older-server measurements, have **not** been repeated.

## Transport

| Fact | Value | Source |
|---|---|---|
| Protocol id | `0x4f457403` | `network/mtp/internal.h` |
| Header | `u32 protocol id`, `u16 sender peer id`, `u8 channel` (7 bytes) | `mtp/internal.h` |
| Packet types | 0 control, 1 original, 2 split, 3 reliable | `mtp/internal.h` |
| Control types | 0 ack, 1 set peer id, 2 ping, 3 disconnect | `mtp/internal.h` |
| Channels | 3 | `mtp/internal.h` |
| Max datagram sent | 512 bytes | `network/connection.cpp` |
| Initial reliable seqnum | 65500 | `mtp/internal.h` |
| Receive window | `0x8000` | `mtp/internal.h` |
| Send window | starts 64, min 32, max 2048 | `mtp/internal.h` |
| Resend timeout | 2x smoothed RTT, clamped 0.1 to 2.0 s, x1.5 per resend | `mtp/impl.cpp` |
| Ping | reliable, channel 0, every 5 s | `mtp/impl.cpp`, `mtp/threads.cpp` |
| Timeout | 30 s (`CONNECTION_TIMEOUT`), also if a reliable packet stays unacked that long | `constants.h`, `mtp/impl.cpp` |
| Peer ids | 0 unassigned, 1 server; server assigns 2 and up | `constants.h`, `mtp/impl.cpp` |
| First packet | empty reliable original on channel 0 from peer 0 | `mtp/threads.cpp` |

## Payload encoding

- Every payload starts with a big-endian `u16` command id (`network/networkpacket.cpp`).
- Integers are big-endian; strings are a `u16` byte length then the bytes; booleans are one byte (non-zero is true); `f1000` is an `i32` times 1000 (`util/serialize.h`, `networkpacket.cpp`).
- Compound types are the plain concatenation of their parts (`NetworkPacket::operator<<` / `>>`, `networkpacket.cpp`): `v2f` is two `f32`, `v3f` three `f32`, `v3s16` three `i16`, `v2s32` two `i32`, `v3s32` three `i32`, all big-endian. A color (`SColor`) is one `u32` holding `0xAARRGGBB`, so the bytes are alpha, red, green, blue.
- A wide string is a `u16` count of UTF-16 code units, then that many big-endian `u16`s. Characters outside the basic plane take a surrogate pair and count as two; the maximum is 65535 units (`WIDE_STRING_MAX_LEN`, `serialize.h`). Chat uses these.
- Not every "fixed-point" field in the comments is one: the `send interval` in `TOCLIENT_AUTH_ACCEPT` is documented as `f1000` in `networkprotocol.h`, but the server writes `g_settings->getFloat(...)` and the client reads a `float`, both a raw `f32` (`server.cpp` `SendAuthAccept`, `clientpackethandler.cpp` `handleCommand_AuthAccept`). Found when a live server's 0.09 decoded as 1035489.8. Treat the comments in `networkprotocol.h` as hints and check the handlers.
- `f32` is raw IEEE-754 big-endian in the default mode. Luanti can switch to a software conversion; assumed to give the same bits (**unverified**).

## Channels and reliability of commands

The client sends each command on a fixed channel, reliably or not, from `serverCommandFactoryTable` in `network/clientopcodes.cpp`. Channel 0 is "everything else", 1 is "Init and Authentication", 2 is "Notifications back to the server". Packet order is only guaranteed inside one channel.

| Command | Id | Channel | Reliable |
|---|---|---|---|
| `TOSERVER_INIT` | `0x02` | 1 | **no** |
| `TOSERVER_INIT2` | `0x11` | 1 | yes |
| `TOSERVER_FIRST_SRP` / `SRP_BYTES_A` / `SRP_BYTES_M` | `0x50` / `0x51` / `0x52` | 1 | yes |
| `TOSERVER_CLIENT_READY` | `0x43` | 1 | yes |
| `TOSERVER_REQUEST_MEDIA` | `0x40` | 1 | yes |
| `TOSERVER_PLAYERPOS` | `0x23` | 0 | no |
| `TOSERVER_CHAT_MESSAGE` | `0x32` | 0 | yes |
| `TOSERVER_INVENTORY_ACTION` | `0x31` | 0 | yes |
| `TOSERVER_INTERACT` | `0x39` | 0 | yes |
| `TOSERVER_NODEMETA_FIELDS` / `INVENTORY_FIELDS` | `0x3b` / `0x3c` | 0 | yes |
| `TOSERVER_DAMAGE`, `PLAYERITEM`, `RESPAWN_LEGACY` | `0x35`, `0x37`, `0x38` | 0 | yes |
| `TOSERVER_MODCHANNEL_JOIN` / `LEAVE` / `MSG` | `0x17` / `0x18` / `0x19` | 0 | yes |
| `TOSERVER_GOTBLOCKS` / `DELETEDBLOCKS` | `0x24` / `0x25` | 2 | yes |
| `TOSERVER_REMOVED_SOUNDS` | `0x3a` | 2 | yes |
| `TOSERVER_HAVE_MEDIA` | `0x41` | 2 | yes |
| `TOSERVER_UPDATE_CLIENT_INFO` | `0x53` | 2 | yes |

- A changed node does not always arrive as `ADDNODE` or `REMOVENODE`: the server may send the whole block again. Seen on a live 5.18.0 server, where the block of a node the player had just dug came again with air there and no node message, some of the time. Why the server chooses one or the other was not checked in its source. The library compares a block it already has with the new one and reports each node that differs, and each node whose metadata differs (a resent block carries the metadata of its nodes).

`TOSERVER_INIT` being unreliable is why the client resends it every 1.5 s until a hello arrives. The server sends its handshake replies (`HELLO`, `AUTH_ACCEPT`, `ACCESS_DENIED`, `SRP_BYTES_S_B`, `ITEMDEF`, `NODEDEF`, `ANNOUNCE_MEDIA`) reliably on channel 0 and `TOCLIENT_MEDIA` on channel 2; the library accepts any channel on receive.

## Versions

- Protocol version **54** is Luanti 5.18.0's (`network/networkprotocol.cpp`: "scheduled bump for 5.18.0"). Luanti accepts 37 and up; the library asks for **46** and up (`TOSERVER_INIT`), so an older server refuses the login with "wrong version".
- Serialization version **29** (`serialization.h`), the same since 5.10.0.
- **A quick rejoin harms servers before 5.18.0.** A departed player stays listed until a cleanup that runs every 0.45 to 0.54 s (`IntervalLimiter` of 0.5 s on 0.09 s steps). 5.10.0 to 5.17.0's `Server::emergePlayer` looks for the name without it (`getPlayer(name)`), so a rejoin in that time creates a second player of the same name. This runs on `TOSERVER_CLIENT_READY` (`handleCommand_ClientReady`, `StageTwoClientInit`). `ServerEnvironment::getPlayer` stops at the first entry of a name, so lookups find the old one and return nothing: 5.10.0 then aborts ("Server::Send() missing peer ID", from `SendInventory`), and later releases stop on any mod that does not expect it (`minetest_game`'s `creative` mod, in `on_joinplayer`). 5.18.0's `emergePlayer` counts the departed player and refuses with "already connected", *after* the client has sent `CLIENT_READY`. Luanti's own client rebuilds textures and node definitions before `CLIENT_READY`, and a requested reconnect needs a button press; neither is a deliberate wait. The library holds `CLIENT_READY` until 1.5 s after `AUTH_ACCEPT` on protocols below 54. Measured on 2026-11-30 against the official images, leaving to the next `CLIENT_READY`: 5.14 and 5.17 stopped at gaps of 64 to 70, 229 to 230, 416 to 432 and (once) 507 ms, and took 39 rejoins each at 566 ms and up; with the 1.5 s hold, 5.10 to 5.17 each took 20 rejoins; 5.18.0 stayed up through 40 immediate ones, refusing most. A busy server may need longer than an idle one.
- **Older servers** (5.10.0, protocol 46, and later), found by comparing the 5.10.0 and 5.18.0 sources. What a server sends differs, among the messages the library reads, only here:
  - Below protocol **48**: `TOCLIENT_ITEMDEF` and `NODEDEF` bodies are **zlib** (`compressZlib`) rather than zstd; `TOCLIENT_ANNOUNCE_MEDIA` is `u16 count`, then per file `string16 name` and `string16` SHA-1 as unpadded base64 (`base64_encode` in `util/base64.cpp`), then `string16 remote servers`; `TOCLIENT_MEDIA` file data is not compressed.
  - Below **51**: an item image in the item definitions is just its name, without an animation (`ItemImageDef::serialize`).
  - Below **52**: `TOCLIENT_INVENTORY` is the bare inventory text, with no length or flag. (`HUD_ADD` and HUD size changes also differ; the library does not read them.)
  - Node definitions, tool capabilities, wear bars, inventory text, map blocks and what the client sends are written and read the same way. Object properties and messages added since are optional fields at the end.
  - The live tests passed against 5.10.0 to 5.17.0 on 2026-12-07, and with the `CLIENT_READY` hold taken out, an immediate rejoin stopped every one of the eight.

## Join sequence

1. C to S `TOSERVER_INIT` (`0x02`): `u8 serialization version (29)`, `u16 0`, `u16 min protocol (46; Luanti's client sends 37)`, `u16 max protocol (54)`, `string player name`. It is unreliable, so the client **resends it every 1.5 s** until a hello arrives. The exact time of the first send relative to connecting is **unverified**; the library sends it immediately.
2. S to C `TOCLIENT_HELLO` (`0x02`): `u8 serialization version`, `u16 unused`, `u16 protocol version`, `u32 auth methods`, `string unused`. The client checks the serialization version is supported.
3. The client picks a mechanism in this order: **SRP (2), then FIRST_SRP (4), then LEGACY_PASSWORD (1)**. If none match, it gives up.
4. Authentication, see below. Ends with S to C `TOCLIENT_AUTH_ACCEPT` (`0x03`): `v3f unused`, `u64 map seed`, `f32 send interval`, `u32 sudo auth methods`. Or `TOCLIENT_ACCESS_DENIED` (`0x0A`).
5. C to S `TOSERVER_INIT2` (`0x11`): one string, the language code. The server reads it only if the payload is non-empty.
6. S to C: `TOCLIENT_ITEMDEF` (`0x3d`), `TOCLIENT_NODEDEF` (`0x3a`), `TOCLIENT_ANNOUNCE_MEDIA` (`0x3c`), then movement, time of day and CSM restriction flags (`handleCommand_Init2`). The server only does this if the client is in the awaiting-Init2 state.
7. C requests media with `TOSERVER_REQUEST_MEDIA`; S answers with `TOCLIENT_MEDIA` bunches. See "Content messages" below.
8. Once item definitions, node definitions and media are all in (`Game::getServerContent`: `mediaReceived() && itemdefReceived() && nodedefReceived()`), C sends `TOSERVER_CLIENT_READY` (`0x43`).
9. The server then sends the player's position, privileges, formspec, inventory and so on. It ignores most packets from a client before this point. The client then sends `TOSERVER_PLAYERPOS` at the recommended interval.

## Denials, kicks and bans

Verified against the 5.18.0 source.

- `TOCLIENT_ACCESS_DENIED` is `u8 code`, `string custom_reason`, `u8 reconnect` (`Server::SendAccessDenied`). The server disconnects the peer right after (`Server::DenyAccess`). The codes are `AccessDeniedCode` in `networkprotocol.h`.
- A kick is the same message with the code `CUSTOM_STRING`. Lua's `core.disconnect_player(name, reason, reconnect)` sets all three (`l_server.cpp`; the reason defaults to "Disconnected."), and `core.kick_player` calls it with "Kicked: reason" or "Kicked." (`builtin/game/misc.lua`).
- `reconnect` is also set by a shutdown that asks for it (`/shutdown -r`, `core.request_shutdown`) and, for a crash, by the `ask_reconnect_on_crash` setting (`server.cpp`).
- There is **no code for a ban**. Luanti's IP ban sends `CUSTOM_STRING` with "Your IP is banned. Banned name was NAME" and no `reconnect`, at `TOSERVER_INIT` and to players online when the ban is made (`Server::denyIfBanned`, `setIpBanned`).
- The `xban2` mod (not part of Luanti; `init.lua` of `minetest-mods/xban2`, master, read 2026-11-29) refuses a join with "Banned: Expires: ..., Reason: ..." and kicks an online player with "Kicked: Banned: ...". Other ban mods may say anything.
- A name already online is refused with `ALREADY_CONNECTED` and no `reconnect` (`handleCommand_Init`).

Seen on a live server (2026-11-29): a mod's kick with and without `reconnect`, a rejoin after it, and `ALREADY_CONNECTED` for a second client of the same name. Not seen live: bans, a shutdown, a crash, a full server.

## Content messages

From protocol 48 on all of these use **zstd**; see "Versions" for older servers. A "long string" is a `u32` length then bytes, at most 64 MiB (`LONG_STRING_MAX_LEN`, `networkpacket.h`). All from `clientpackethandler.cpp`, `serverpackethandler.cpp`, `server.cpp` and `networkprotocol.h`.

| Message | Id | Layout |
|---|---|---|
| `TOCLIENT_ITEMDEF` | `0x3d` | long string: zstd of the serialized `ItemDefManager` |
| `TOCLIENT_NODEDEF` | `0x3a` | long string: zstd of the serialized `NodeDefManager` |
| `TOCLIENT_ANNOUNCE_MEDIA` | `0x3c` | long string: zstd of a `string16array`; then 20 raw SHA-1 bytes per name, in the same order; then a `u16` string of comma-separated remote media server URLs |
| `TOSERVER_REQUEST_MEDIA` | `0x40` | `u16 count`, then that many `u16` strings (names) |
| `TOCLIENT_MEDIA` | `0x38` | `u16 bunch count`, `u16 bunch index`, `u32 file count`, then per file a `u16` string name and a long string of zstd data |
| `TOCLIENT_MOVEMENT` | `0x45` | twelve raw `f32`: acceleration default, air, fast; speed walk, crouch, fast, climb, jump; liquid fluidity, fluidity smooth, liquid sink; gravity (`Server::SendMovement`, `handleCommand_Movement`). The header calls them `f1000`; they are not |
| `TOCLIENT_TIME_OF_DAY` | `0x29` | `u16 time`, raw `f32 speed` (header says `f1000`). The client takes the time modulo 24000 |
| `TOCLIENT_CSM_RESTRICTION_FLAGS` | `0x2a` | `u64 flags`, `u32 node range` (header lists only a `u32`; `server.h`/`client.h` declare a `u64` and a `u32`) |
| `TOSERVER_CLIENT_READY` | `0x43` | `u8 major, u8 minor, u8 patch, u8 reserved`, `u16` string version, `u16 formspec API version` |

- `string16array` (`deserializeString16Array`, `serialize.cpp`): `u32 count`, that many `u16` lengths, then the contents back to back.
- The client accepts one announcement only; a second is logged and ignored. Files are requested in a single `REQUEST_MEDIA` (Luanti aborts above 65535 names). If every announced file is already cached, no request is sent. The library has no cache yet, so it requests everything.
- The server skips names it does not have, and refuses to send the same name to a client twice (`markMediaSent`), so a client that loses a file cannot ask again. A client waiting on a skipped file would wait forever; Luanti's own client has the same weakness.
- A file whose hash does not match is still marked received, so a hostile or buggy server cannot stall the join with one, but it is neither loaded nor cached (`conventionalTransferDone` sets `received`; `checkAndLoad` returns false before `loadMedia` and before the cache update). The library delivers such a file flagged `verified: false` and does not cache it.
- Luanti's client looks every announced file up in its media cache (`cache/media`, keyed by the hex SHA-1) first and requests only the misses; a cached file whose contents do not match is treated as a miss (`tryLoadFromCache`, `checkAndLoad`). It stores each received file that matches its hash. the library's `MediaCache` does the same with its own directory layout (files named by lowercase hex SHA-1); sharing a directory with Luanti's cache is not verified.
- Remote media servers (`ClientMediaDownloader`, `clientmedia.cpp`): the announcement's last string is a comma separated list of base URLs (each trimmed, empty entries dropped). The client first asks every server for `<base>index.mth` (the names are appended directly, so a base normally ends in `/`), which is `u32 'MTHS'`, `u16 version (1)`, then 20 bytes per SHA-1; anything else, or a size that is not 6 mod 20, is rejected. For each file still needed it then fetches `<base><lowercase hex sha1>` from the listed server with the fewest active transfers; a failed or mismatching download makes it try the next listed server. It sends `Referer: minetest://<address>:<port>`. At least 84 transfers run at once. Whatever remains when all HTTP transfers have ended is requested from the game server with `REQUEST_MEDIA`. If the server names no remote servers, or cached files already cover everything, the HTTP stage is skipped. The library does the same (`http_media.rs`) behind the `http-media` feature, with 64 at once, `https` as well as `http` only, and a size cap on every response; Luanti's cURL timeouts and its handling of redirects were not read, so the library's are its own (10 s to connect, 15 s of silence, 5 redirects).
- `CLIENT_READY`: the server reads the final `u16` only if two bytes remain and assumes 1 otherwise (`handleCommand_ClientReady`). The library sends its own version (`ferris-luanti x.y.z`) and, unless a program sets another, formspec version 12, which is what the 5.18.0 client sends (`FORMSPEC_API_VERSION`, `networkprotocol.cpp`; `Client::sendReady`, verified). It was 1, which is what the server assumes without one, until a mod (`i3`) refused that.
- The decompressed bodies are the `ItemDefManager` / `NodeDefManager` serializations, described in "Definitions" below.
- The library caps any one decompressed block at 128 MiB (its own limit).

## The map

From `clientpackethandler.cpp` (`handleCommand_BlockData`, `AddNode`, `RemoveNode`), `mapblock.cpp` (`MapBlock::serialize`, `deSerializeUncompressed`), `mapnode.cpp` (`serializeBulk`, `deSerializeBulk`, `serializedLength`), `mapblock.h`, `clientiface.cpp` (`GetNextBlocks`) and `serverpackethandler.cpp`. Only serialization version 29 (what protocol 54 uses) is handled; a server that reports an older one is refused, since the block format changed at 29.

| Message | Id | Layout |
|---|---|---|
| `TOCLIENT_BLOCKDATA` | `0x20` | `v3s16 block position`, then a zstd-compressed block, then `u8` network version (read and ignored) |
| `TOCLIENT_ADDNODE` | `0x21` | `v3s16 position`, node (`u16 content, u8 param1, u8 param2`), `bool keep metadata` |
| `TOCLIENT_REMOVENODE` | `0x22` | `v3s16 position` |
| `TOSERVER_GOTBLOCKS` | `0x24` | `u8 count` (at most 255), then that many `v3s16`; channel 2, reliable |

- A block is 16 by 16 by 16 nodes. The decompressed block is `u8 flags` (bit 0 underground, bit 3 *not* generated), `u16 lighting complete`, `u8 content width` (1 or 2), `u8 params width` (must be 2), then the bulk node data: every content id (`content width` bytes each, big-endian), then every `param1`, then every `param2`, then the node metadata. Node `(x, y, z)` within a block is at index `x + 16 y + 256 z`. A width-1 id above 0x7f takes the top nibble of its `param2` as its own low nibble (`deSerializeBulk`). The library does not read the metadata yet (a single `0` byte means none).
- A client ignores a `BLOCKDATA` shorter than 6 bytes or with a block position beyond 1937 in any axis (`31007 / 16`); a block it cannot decode is an error.
- `ADDNODE` and `REMOVENODE` for a node whose block has not been received are dropped (the map throws `InvalidPositionException` and the client catches it). A removed node becomes `CONTENT_AIR` with parameters 0; the client recomputes light itself, which the library does not do.
- **Acknowledgements:** the server tracks blocks it has sent and not had acknowledged, and stops at `max_simultaneous_block_sends_per_client` (default 50). Luanti's client acknowledges after meshing the block; the library acknowledges as soon as the block arrives (and does so even when it does not keep the map).
- **The server sends only a small area until told otherwise.** `GetNextBlocks` limits the radius to `wanted_range + 1` blocks, where `wanted_range` is what the client last reported in `TOSERVER_PLAYERPOS`, and a player's starts at 0. Against the live test server a client that never sent `PLAYERPOS` got 32 blocks in total, all within one block of the spawn, and one that asked for a range of 6 got over 200 and kept receiving. `max_block_send_distance` (default 13) caps it from the server side.
- The server sends a block again when it changes (lighting included), so a position can arrive more than once.

## The player

| Message | Id | Layout |
|---|---|---|
| `TOSERVER_PLAYERPOS` | `0x23` | `v3s32 position*100`, `v3s32 speed*100`, `s32 pitch*100`, `s32 yaw*100`, `u32 keys`, `u8 fov*80`, `u8 wanted range` (blocks), `u8 camera inverted`, `f32 movement speed`, `f32 movement direction`; channel 0, **unreliable** |
| `TOCLIENT_MOVE_PLAYER` | `0x34` | `v3f position`, `f32 pitch`, `f32 yaw` (raw floats; the header calls them `f1000`) |
| `TOCLIENT_MOVE_PLAYER_REL` | `0x5d` | `v3f` added to the position |
| `TOCLIENT_HP` | `0x33` | `u16 hp`, optional `bool damage effect` (true if absent). The header says one byte; the handler reads a `u16` |
| `TOCLIENT_BREATH` | `0x4e` | `u16` |
| `TOCLIENT_PRIVILEGES` | `0x41` | `u16 count`, then that many `u16` strings |
| `TOCLIENT_DETACHED_INVENTORY` | `0x43` | `string16 name`, `u8 keep`; if `keep` is 0 the inventory is removed, otherwise `u16` (the length of the rest modulo 65536, "to keep compatibility with 5.0.0 clients", which the client skips) and the inventory text to the end of the packet (`Server::sendDetachedInventory`, `Client::handleCommand_DetachedInventory`) |
| `TOCLIENT_HUD_SET_PARAM` | `0x4d` | `u16 param`, `string16 value` (`Server::SendHUDSetParam`, `Client::handleCommand_HudSetParam`). Param 1 (`HUD_PARAM_HOTBAR_ITEMCOUNT`) is the hotbar size: a 4-byte big-endian `s32`, used only from 1 to 32 (`HUD_HOTBAR_ITEMCOUNT_MAX`); the default is 8 (`HUD_HOTBAR_ITEMCOUNT_DEFAULT`). Params 2 and 3 are the hotbar images (`hud_element.h`), not used |

- **Units:** positions are in units of one tenth of a node (`BS` is 10): a player standing on the node at `(3, 0, 2)` is at about `(30, 5, 20)`. In `PLAYERPOS` they are multiplied by a further 100 and truncated to integers, so 1/1000 node precision. Angles are degrees; the field of view is in radians, sent as `fov * 80` so that pi fits a byte.
- The client reports about every `send_interval` seconds (the value in `AUTH_ACCEPT`, 0.09 on the test server), only while something changed, plus up to five repeats of an unchanged state because the packets are unreliable (`Client::sendPlayerPos`, `m_playerpos_repeat_count`).
- The server accepts the position as long as the move is not faster than the speed limits, otherwise it resets the player and sends `MOVE_PLAYER` (`checkMovementCheat`). A client must not report a position before the server has placed it, or it would move the player to the origin. After `CLIENT_READY` the server sends `MOVE_PLAYER` once or twice with the spawn position.
- The key bits, `movement speed` and `movement direction` are how a client says what it is doing; the library reports no keys and no movement.

## Inventory

| Message | Id | Layout |
|---|---|---|
| `TOCLIENT_INVENTORY` | `0x27` | `u32`-length string (the serialized inventory), `u8 skip wield animation` (protocol 52 and up; older servers send the text bare) |
| `TOSERVER_INVENTORY_ACTION` | `0x31` | the action as text, filling the rest of the packet. Reliable, channel 0 |

- The inventory text (`Inventory::serialize`, `InventoryList::serialize`): per list `List <name> <size>`, `Width <n>`, then one line per slot, `Item <itemstring>` or `Empty` (or `Keep`, meaning unchanged), `EndInventoryList`; after all lists `EndInventory`. An incremental update writes `KeepList <name>` for lists that did not change. A list the update does not name is removed. Applying it throws on a missing terminator or too many items.
- Item strings (`ItemStack::serialize` and `deSerialize`): the name (JSON-quoted if it has a space, a control character, a byte of 0x7f or more, or a quote), then optionally a space and the count, a space and the wear, a space and the metadata (JSON-quoted when needed, which for the current format it always is, as it starts with byte 1). Metadata is ` key  value  key  value `; an older plain string is the value of the empty key. A count that is not a number is read as 1 with a warning; a bad wear is an error.
- Actions (`InventoryAction::serialize` in `inventorymanager.h`): `Move <count> <from inv> <from list> <from index> <to inv> <to list> <to index>`, `MoveSomewhere` (the same without the destination index), `Drop <count> <inv> <list> <index>`, `Craft <count> <inv>`. Locations are `current_player`, `player:<name>`, `nodemeta:<x>,<y>,<z>` and `detached:<name>`. A count of 0 means everything.
- The player's own lists in `minetest_game` are `main` (32 slots, the first 8 are the hotbar), `craft` (9), `craftpreview`, `craftresult`, and the creative lists. Seen live: `main` and `craft` present, `main` width 0.
- Checked live: after `/giveme default:dirt 5` the server sent the inventory with the stack in slot 0; `Move 0 current_player main 0 current_player main 3` moved it; selecting slot 3 and sending `PLACE` against the ground put `default:dirt` above it (`ADDNODE`).

## Interaction

| Message | Id | Layout |
|---|---|---|
| `TOSERVER_INTERACT` | `0x39` | `u8 action`, `u16 selected slot`, `u32` length and a serialized pointed thing, then the same fields as `PLAYERPOS` after its command id. Reliable, channel 0 |
| `TOSERVER_PLAYERITEM` | `0x37` | `u16 slot`. Reliable, channel 0 |

- Actions (`InteractAction`): 0 start digging (or punch an object), 1 stop digging, 2 digging completed, 3 place, 4 use, 5 activate (use on nothing). The `networkprotocol.h` comment for the tail of `INTERACT` (`v3s32`s then an optional flags byte) is out of date: `Client::interact` calls `writePlayerPos`, the same as `PLAYERPOS`.
- Pointed thing (`PointedThing::serialize`): `u8 version (0)`, `u8 type` (0 nothing, 1 node, 2 object), then for a node `v3s16 under` and `v3s16 above`, for an object `u16 id`. The server rejects another version or an unknown type.
- The server applies the position in the packet first, then needs the `interact` privilege, a selected slot below the player's hotbar size, and (with the `anticheat_flags` interaction check, when not singleplayer) a target within reach of the eyes. A refusal is silent for the sender apart from the node prediction fix-up (the node is sent again). Digging with the anti-cheat check on needs `START_DIGGING` for the same node before `DIGGING_COMPLETED`, a wielded tool or hand that can dig it, and enough time passed or time in the player's dig pool (`handleCommand_Interact`).
- Checked live: `START_DIGGING`, 1.5 s, `DIGGING_COMPLETED` on the node under a freshly joined player (empty hand, `default:dirt_with_snow`) removed it, and the server sent `REMOVENODE`.

## Dig times and reach

Not messages but the rules the server applies to an `INTERACT`, which a client has to follow for a dig to count (`tool.cpp`, `serverpackethandler.cpp`, `itemdef.cpp`, `player.cpp`, verified in 5.18.0):

- **Which item digs:** the selected slot of `main`, or if that is empty the first slot of the `hand` list (a game may not have one). The item's tool capabilities, else the hand item's, else those of the item with the empty name, which every game registers as the hand. If that cannot dig the node, the server tries the hand's again with no wear.
- **`getDigParams`:** unless the tool has a `dig_immediate` capability, a node in group `dig_immediate` 2 takes 0.5 s and 3 is instant, with no wear. Otherwise, for each group capability of the tool whose `maxlevel` is at least the node's `level` group, the time is the entry for the node's rating in that group (none, no dig); a level difference above 1 divides the time by it. The quickest one wins. Wear per use is `65536 / uses`, with `uses = cap.uses * 3^leveldiff` capped at 65535, and one extra point late in the tool's life when the division is not exact (`calculateResultWear`).
- **When the server accepts `DIGGING_COMPLETED`** (with `anticheat_flags` digging, on by default outside singleplayer): the player started digging the same node, the node is diggable, and either the dig time is over 2 s and the time since the start is more than `time / 1.2`, or the player's "dig pool" has the time to spare. A refusal sends nothing back apart from restoring the node.
- **Reach** (`getToolRange`, `checkInteractDistance`): the range of the wielded item, else of the hand, else 4 nodes (an item's `range`, or its `"range"` metadata); the target (a node's center, or an object's base position) may be that plus 2.6 nodes from the player's **eyes**, which are the feet position plus the `eye_height` property (1.625 for players by default). With `anticheat_flags` interaction, on by default outside singleplayer.
- Checked live on the test server (creative mode, hand reach 10): the dig time computed from the server's definitions for dirt was 0.164 s; digs 11.5 to 12.5 nodes from the eyes were accepted and ones 13.2 and further were ignored. The exact edge, 12.6, was not probed more finely.

## Node metadata and dropped blocks

| Message | Id | Layout |
|---|---|---|
| `TOCLIENT_NODEMETA_CHANGED` | `0x59` | `u32`-length string of **zlib**-compressed `NodeMetadataList` with absolute positions, including entries that are now empty (`Server::sendMetadataChanged`, `handleCommand_NodemetaChanged`) |
| `TOSERVER_DELETEDBLOCKS` | `0x25` | `u8 count`, then that many `v3s16` block positions; at most 255. Reliable, channel 2 |

- **`NodeMetadataList`** (`nodemetadata.cpp`): `u8 version` (0 is "nothing", above 2 an error), `u16 count`, then per entry a position and the metadata. A position is three `s16` (absolute) or in a map block one `u16`, `(z * 16 + y) * 16 + x`. Metadata: `u32 field count`, per field `string16 name`, `string32 value` and, from version 2, a `u8` private flag; then the node's inventory in the text format of the Inventory section, through `EndInventory`. A repeated position is ignored.
- In a map block (serialization 29) the metadata comes straight after the bulk node data and holds only nodes that have some. `NODEMETA_CHANGED` replaces the metadata of each node it names; the client ignores nodes in blocks it does not have. `ADDNODE` with `keep_metadata` false and `REMOVENODE` remove a node's metadata (`addNodeAndUpdate`).
- **Detached inventories** are kept by name; an update replaces what the text names, as for the player's own inventory, and a removal deletes it. A form or action refers to one as `detached:<name>`. On a live 5.18.0 server in creative mode the client was sent `trash`, a one-slot `main` list, when joining, and moving an item to `detached:trash` with a `Move` action emptied the slot it came from. One the test mod made, changed and removed (`create_detached_inventory`, `set_stack`, `remove_detached_inventory`) arrived, was updated and went. The library ignores an update that does not parse (the whole message), which is a choice, not something checked against Luanti.
- **The hotbar** has `min(size of the main list, hotbar_itemcount)` slots (`Player::getMaxHotbarItemcount`), and the server ignores a `PLAYER_ITEM` for a slot at or past that, or any while it is 0 (`handleCommand_PlayerItem`); a live server sent no `HUD_SET_PARAM` at joining (8 slots of the 32-slot `main` list were used). After `hud_set_hotbar_itemcount` (the test mod) the client was sent the new size, 3 and then 16, and applied it.
- A placed `default:chest` arrived with the fields `infotext` (and a 32-slot `main` list in the inventory); `/giveme` items moved into it with an `InventoryLocation::NodeMeta` `Move` came back in the next metadata update.
- **Dropping blocks:** the server remembers which blocks it sent (`m_blocks_sent`) and does not send them again unless the client says it deleted them (`handleCommand_DeletedBlocks` calls `SetBlockNotSent`). Luanti's client drops blocks unused for `client_unload_unused_data_timeout` (600 s) or beyond a block limit; the library drops by distance instead. The server leaves out all-air blocks farther than a short distance from the player (`RemoteClient::GetNextBlocks`: "if block is not close, don't send it if it consists of air only"), so blocks in the open sky can be missing from the map without being solid.
- **Walking** is not a message: the server believes reported positions if they are not faster than the player can walk or jump, with a time budget (`checkMovementCheat`: `walk` and `crouch` speeds, doubled jump speed, `anticheat_movement_tolerance`). `TOCLIENT_MOVEMENT` carries the speeds and gravity; Luanti's own client doubles the gravity (`ClientEnvironment::step`). Default player collision box is `(-0.3, 0, -0.3)` to `(0.3, 1.77, 0.3)` and the step height 0.6 (`PlayerSAO`, `PLAYER_DEFAULT_STEPHEIGHT`). `facedir` turns rotate boxes with `rotateXZBy` (`MapNode::getNodeBoxes`).
- **How the client moves** (Luanti 5.18.0, `LocalPlayer::applyControl`, `LocalPlayer::move`, `LocalPlayer::accelerate`, `ClientEnvironment::step`; read for behavior, not copied). The movement settings arrive multiplied by `BS` (10) (`handleCommand_Movement`), so in nodes the accelerations are ten times the setting: 30 on the ground and 20 in the air by default, and the client adds them to `BS` again per second. The step is cut into pieces of at most 0.01 s (`dtime_max_increment`). Each piece: the wanted speed is the walking speed (`movement_speed_walk * speed_walk`, or `_crouch * speed_crouch` when sneaking outside liquids) times the analog input, with the vertical part swimming or climbing speed; the speed follows it by at most `inc * speed` per piece, with the air value when not touching the ground (and not climbing or in a liquid) or when jumping; gravity is `2 * movement_gravity * gravity`, but `2 * movement_liquid_sink * liquid_sink` in a liquid unless swimming vertically, and 0 when climbing; a node with `move_resistance` above 0 pulls the speed back by `|v| / fluidity` (at most `fluidity_smooth`) scaled by `resistance * 0.3 + 0.7`, times `dt * 100`, in `BS` units. Then `move`: the liquid test uses the node at the feet plus 0.1 nodes when already in a liquid and plus 0.5 when not (so leaving is harder than entering), the "stable" one the node at the feet, and climbing is a `climbable` node at the feet plus 0.5 or minus 0.2. Jumping needs to be on the ground and not climbing, and the speed must be at least -0.5 nodes a second.
- **Objects, groups, flying and autojump** (`add_object_boxes`, `collisionMoveSimple`, `LocalPlayer::applyControl`, `move`, `getSlipFactor`, `handleAutojump`; read, not copied). Other objects collide only if their properties say `physical` and `collide_with_objects`, with their `collisionbox` at their position; the player's own object is left out. Moving into a `bouncy` node faster than 3 nodes a second sends the speed back multiplied by `-abs(bouncy) / 100` (on any axis, and the landing then does not count as touching the ground); jumping while bouncing up (`bouncy` > 0) adds `jump / (1 + vy * 2.8 / jump)` and sneaking adds `-vy / 3`; a negative `bouncy` limits the bounce to a normal jump. `slippery` `n` on the node stood on divides the acceleration by `n + 1` (by `2n + 1` when not trying to move). `disable_jump` is read from the node stood on and the one above it, and stops jumping and swimming or climbing up; `disable_descend` stops sneaking down in liquids and on ladders. With the `fly` privilege and `free_move` there is no gravity, jump goes up at the walking speed (fast speed when `fast_move`, as `always_fly_fast` defaults to on) and sneak goes down; `fast` needs the `fast` privilege and `fast_move`, and the fast speed is used when the fast key is held (`aux1`) walking, or always while flying fast; noclip needs `noclip`, `free_move` and the setting, and then only integrates the speed. Autojump presses jump for 0.1 s when the player is moving, could jump, ran into a node sideways, has nothing solid above its head, and would get at least 1% further horizontally by jumping (checked at the top of a jump without stepping).
- **Controls settings** (`LocalPlayer::applyControl`, `accelerate`): `aux1_descends` makes the fast key (aux1) go down when flying (`-speed_fast` with `fast_move`, else `-speed_walk`), swimming (`-speed_walk`) and climbing (`-speed_climb`), turns sneak-descending off, and otherwise acts as the turbo key; `fast_climb` (fast swimming and climbing with the key) is only without it. `always_fly_fast` (on by default) makes flying with `fast_move` fast without the key. `pitch_move` (when flying or swimming) turns the wanted speed and the speed by the pitch about the sideways axis (`rotateYZBy(-pitch)` before comparing, `rotateYZBy(pitch)` after, Luanti's pitch is positive looking down), and swimming while it is moving (a wanted speed above 0.01) does not sink. The library assumes the player moves the way it looks, as it has no separate yaw.
- **Sneak glitch** (`physics_override.sneak_glitch`, `updateSneakNode`, `LocalPlayer::move`): without it the nodes above the sneak node must be free for the body's height, with it only the one above; with it a solid node two above and a free one three above is a "sneak ladder", which lets the player jump in the air and limits the sneaking range to 0.4 nodes; and a sneaking body is lifted (0.22 times the height difference per second) onto the sneak node's top when that is higher than a step, as long as the place it is lifted to is free.
- **Attachments** (`GenericCAO::setAttachment`, `updateAttachments`, `getPosition`; `setPitchYawRollRad`, Irrlicht `CMatrix4::setRotationRadians`): an attached object is at the parent's position plus the attachment offset (in `BS` units) turned by the parent's rotation (`setPitchYawRoll` of its pitch, yaw and roll degrees) and, up the chain, by each parent's attachment rotation (Irrlicht Euler angles); the offset is from the bone when one is named, which the library does not know and ignores. An attachment to an object that is not known applies once it is. The local player's position is copied from its object while attached, and its speed is set to 0 (`LocalPlayer::move`, `applyControl`).
- **Sneaking** keeps the player on the node it last stood on (`LocalPlayer::updateSneakNode`): the candidates are the node under the feet and its eight horizontal neighbors that have collision boxes, the middle must be within 0.55 nodes plus 0.49 of the body's width of the node's middle, and the nodes above (as many as the body is tall) must have no collision boxes; the position is then limited to the node's box widened by 0.49 of the body's size. The sneak glitch and ladder variants are not modeled.
- **Node boxes** (`transformNodeBox` in `mapnode.cpp`, `MapNode::getFaceDir`, `getWallMounted`, `getLevel`): a fixed box is turned about the vertical axis by `facedir & 3` (1 is `rotateXZBy(-90)`, 2 is 180, 3 is 90) and then by the axis in `facedir >> 2` (`rotateYZBy(90)` for 1, -90 for 2, `rotateXYBy(-90)`, 90 and -180 for 3, 4 and 5); a wallmounted node uses the `wallmounted_to_facedir` table (20, 0, 17, 15, 8, 6, 21, 1) for fixed boxes. A leveled box's top is `-0.5 + level / 64`, where the level is 8 for a liquid source, `param2 & 7` for flowing liquids, `param2 & 0x7f` for `leveled` nodes (the definition's `leveled` if that is 0). Wallmounted boxes: 0 top, 1 bottom, 2 to 5 the side box turned 180, 0, -90 and 90 degrees, and 6 and 7 the top and bottom turned 90 and -90. A connected box adds the `connect_*` or `disconnected_*` boxes for each of the six sides (bits 1 top, 2 bottom, 4 front -z, 8 left -x, 16 back +z, 32 right +x), `disconnected` when no side connects and `disconnected_sides` when none of the four sides does. A side connects (`nodeboxConnects`) when the neighbor's id is in the node's `connects_to_ids` and, if the neighbor is also a connected box, that lists this node's id back; otherwise when the neighbor declares no `connect_sides` or declares the face (turned by `param2 & 3` for facedir and 4dir neighbors). Only a node whose draw type is `nodebox` with a connected `node_box` looks at its neighbors, and its collision boxes are not turned.

## Formspecs

| Message | Id | Layout |
|---|---|---|
| `TOCLIENT_SHOW_FORMSPEC` | `0x44` | `u32`-length formspec, `string16` form name; an empty formspec closes the form (`handleCommand_ShowFormSpec`) |
| `TOCLIENT_INVENTORY_FORMSPEC` | `0x42` | `u32`-length formspec: the player's own inventory screen |
| `TOCLIENT_FORMSPEC_PREPEND` | `0x61` | `string16` (a `u16` length, unlike the other two): text put in front of every formspec that has no `no_prepend[]` |
| `TOSERVER_INVENTORY_FIELDS` | `0x3c` | `string16` form name, `u16` count, then per field `string16` name and `u32`-length value. Reliable, channel 0 |
| `TOSERVER_NODEMETA_FIELDS` | `0x3b` | `v3s16` position, then the same as above |

- **Language** (`GUIFormSpecMenu::regenerateGui`, `parseElement`, `split` and `unescape_string` in `util/string.h`): the text is split on `]` (a backslash escapes the next character, and is kept), each piece at its first `[` into a name and its arguments, which are split on `;` (and the numbers in them on `,`). Argument counts are checked per element and a wrong one is logged and skipped. Labels, defaults and items are unescaped; names are not. Counts of arguments (parts) per element: `button` 4, `button_url` 5, `field` 3 or 4 (old, no position) or 5 or more, `pwdfield` 4, `checkbox` 3 or 4, `dropdown` 5 or 6, `scrollbar` 5, `tabheader` 4, 6 or 7, `textlist` 4 to 6, `table` 4 or 5, `list` 4 or 5, `image` 2 to 4, `item_image` 3, `label` 2 (3 in real coordinates), `vertlabel` 2, `image_button` 5, 7 or 8, `item_image_button` 5, `box` 3, `hypertext` 4.
- **Other elements that shape answers** (`parseAnimatedImage`, `parseButton`, `GUIButtonKey`, `parseScrollBar`): an animated image sends the frame it shows, from 1, starting at `frame start` kept within the frames. A `button_key[x,y;w,h;name;key]` sends the captured key's name (`KeyPress::sym`) in an answer made when it is captured, and only then. A scrollbar's value is kept between the `min` (0) and `max` (1000) that the last `scrollbaroptions[]` before it set; a max below the min counts as the min.
- **Layout** (`GUIFormSpecMenu::regenerateGui` and the element parsers): positions are in units of an inventory slot (`imgsize`). Real coordinates are on from `formspec_version` 2 unless `real_coordinates[]` says otherwise; the prepend is parsed in the old system unless it says otherwise. The old system has `spacing` = (5/4, 15/13), `padding` 3/8 and button half-height 15/13 x 0.35; a form of `size[w,h]` is (3/4 + 5/4 (w-1) + 1) by (3/4 + 15/13 (h-1) + 1 + 2/3 of that half-height). Each element type then has its own offsets (see `formspec/layout.rs`). In real coordinates a label is placed by the middle of its first line, a vertical label by its middle across, a tab header by its bottom, list slots are 1/4 apart, and an `auto_clip` background extends past the form by its position.
- **Hypertext actions** (`GUIHyperText::OnEvent`, `ParsedText::parseTag`): clicking `<action name=NAME>` sends the element's name with the value `action:NAME` in an answer made by the click, and only then. A `url` attribute also opens a link dialog. The markup is the element's text with the formspec escaping removed and then translated; a backslash makes the next character text, and a tag that does not parse stays text.
- **Translation markup** (`translate_string` in `util/string.cpp`): `ESC (T@domain)` starts a translated text, `ESC (T@domain@number)` one with a plural number, `ESC F` starts an argument and `ESC E` ends either. The template is the text with each argument replaced by `@1` to `@9` (a literal `@` doubled), looked up in the translations, and filled in again; other escapes inside a template are dropped. Without a translation the template is used as it is. Only a plain button (`button`, `button_exit`, `button_url`...) sends its translated label as its value (`parseButton`); image buttons, item image buttons and dropdowns send their text with the markers still in (`parseImageButton`, `parseItemImageButton`, `parseDropDown`).
- **Answers** (`GUIFormSpecMenu::acceptInput`, `OnEvent` and the element parsers): only inputs flagged `send` go in an answer. Named text fields, password fields, text areas, dropdowns, scrollbars and animated images always are. A checkbox, table, text list and tab header are flagged **only** while handling their own change, which sends an answer at once, and a button only while it is pressed. A change of a dropdown leaves the other dropdowns out. Values: field text, `true` or `false` for a checkbox, the selected text of a dropdown (or its number from 1 with an index event), the tab number, `VAL:n` for a scrollbar (`CHG:n` in the answer to its own change), `CHG:row` (text list) or `CHG:row:column` (table) or `DCL:` for a double click, and the frame number from 1 for an animated image. A pressed button adds its name with its label as the value, and an exit button adds `quit` = `true`. Escape sends only `quit`, or the flagged inputs and `try_quit` with `allow_close[false]`. Enter in a field adds `key_enter` and `key_enter_field`, and closes the form (`quit`) unless `field_close_on_enter[name;false]`; Enter elsewhere adds `key_enter` and closes; the up and down arrows add `key_up` or `key_down` and do not close. A dropdown starts on its first entry unless the formspec gives another number; 0 selects nothing. A field without a name is only a label.
- **Limits**: the server ignores answers with 640 KiB or more of names and values together (`pkt_read_formspec_fields`). A node's form (`NodeMetaFields`) needs the `interact` privilege and the node in reach; an inventory answer's form name must be the one the server showed (or empty), and the server drops the form's state when it sees `quit`.
- **Node forms**: a node whose metadata has a `formspec` field opens it when right-clicked and nothing else claims the click (`game.cpp`: `showNodeFormspec`); `${name}` as the whole default text of a field, or the whole text of a label, is replaced by the node's metadata field (`NodeMetadataFormSource::resolveText`). `default:sign_wall_wood` has `field[text;;${text}]` there and saves only when the answer has `quit`, which Enter in the field provides.
- Checked live: a placed sign's form (with the prepended `bgcolor`, `listcolors` and `background` elements ahead of its field) was answered with `text`, `key_enter`, `key_enter_field` and `quit`, and the sign's `text` and `infotext` metadata changed; right-clicking a placed chest made the server show `default:chest` with `list[nodemeta:x,y,z;main;...]` and the player's own lists.

## What map the server sends

- The server sends a block only if it is **in sight of the player's camera** (`RemoteClient::GetNextBlocks`: "Don't generate or send if not in sight", using the eye position and the pitch, yaw and field of view from `TOSERVER_PLAYERPOS`), apart from the blocks very close to the player, and only within the range the client reported. It also omits all-air blocks that are not close, and goes nearest first, a limited number at a time until acknowledged (`GOTBLOCKS`). A client that never turns, or hovers looking level, therefore does not get the ground below it: seen on the test server, where a client floating at y=30 looking along +z never received the blocks 22 nodes beneath it, while the bot standing on the ground did.
- Death is an ordinary form: `core.show_death_screen` shows `__builtin:death` (a `button_exit` named `btn_respawn`), and the server respawns the player when it gets `quit` for that form while the player's health is 0 (`builtin/game/death_screen.lua`). There is no separate respawn message to send in 5.18 (`TOSERVER_RESPAWN_LEGACY` exists for old servers).

## Objects and the player list

| Message | Id | Layout |
|---|---|---|
| `TOCLIENT_ACTIVE_OBJECT_REMOVE_ADD` | `0x31` | `u16 removed count`, that many `u16 id`; `u16 added count`, then per object `u16 id`, `u8 type`, `u32 length` and the init data (`handleCommand_ActiveObjectRemoveAdd`, `Server::SendActiveObjectRemoveAdd`) |
| `TOCLIENT_ACTIVE_OBJECT_MESSAGES` | `0x32` | repeated to the end of the packet: `u16 id`, `u16 length`, message (`handleCommand_ActiveObjectMessages`) |
| `TOCLIENT_UPDATE_PLAYER_LIST` | `0x56` | `u8 kind` (0 init, 1 add, 2 remove), `u16 count`, that many `u16` strings (`handleCommand_UpdatePlayerList`) |

- **Init data** (`PlayerSAO::` and `LuaEntitySAO::getClientInitializationData`, `GenericCAO::processInitData`): `u8 version` (the client rejects 0), `string16 name` (a player's name, or the entity's registered name), `u8 is_player`, `u16 id`, `v3f position`, `v3f rotation`, `u16 hp`, `u8 message count`, then that many `u32`-length messages. Both players and entities are sent as type 101 (`ACTIVEOBJECT_TYPE_GENERIC`).
- **Object messages** start with a `u8` command (`ActiveObjectCommand` in `activeobject.h`). `AO_CMD_UPDATE_POSITION` (1) is `v3f position, velocity, acceleration, rotation`, `u8 interpolate`, `u8 is_end`, `f32 update interval` and an optional `u8 interpolate rotation` (`UnitSAO::generateUpdatePositionCommand`, `GenericCAO::processMessage`). These are raw floats in `BS` units (ten per node); a position of `(0, 110, 0)` was a player standing at node height 11 on the test server. Other commands read:
  - `AO_CMD_SET_PROPERTIES` (0): `u8 version (4, the only one the client reads)`, `u16 hp_max`, `u8 physical`, `u32` (the removed weight), collision box and selection box (`v3f` min and max each), `u8 pointable` (0 not, 1 yes, 2 blocking, anything else yes), `string16 visual`, `v3f visual_size`, `u16` count of `string16` textures, `v2s16 spritediv`, `v2s16 initial_sprite_basepos`, `u8 is_visible`, `u8 makes_footstep_sound`, `f32 automatic_rotate`, `string16 mesh`, `u16` count of `u32` ARGB colors, `u8 collide_with_objects`, `f32 stepheight`, `u8 automatic_face_movement_dir`, `f32` its offset, `u8 backface_culling`, `string16 nametag`, ARGB nametag color, `f32 automatic_face_movement_max_rotation_per_sec`, `string16 infotext`, `string16 wield_item`, `s8 glow`, `u16 breath_max`, `f32 eye_height`, `f32 zoom_fov`, `u8 use_texture_alpha`. Then, each only if bytes remain: `string16 damage_texture_modifier`, `u8 shaded` (5.3); `u8 show_on_minimap` and an ARGB nametag background, where `0x00010101` means unset (5.4); `u8 rotate_selectionbox` (5.7); `u16 node content`, `u8 param1`, `u8 param2` (5.12); `u32 nametag_fontsize` (`U32_MAX` unset) and `u8 nametag_scale_z` (5.14); `u8 step_up_mode` (5.16) (`ObjectProperties::serialize` and `deSerialize`). For the local player the client takes its collision box and `eye_height` from this (`GenericCAO::processMessage`); lengths are in nodes.
  - `AO_CMD_PUNCHED` (4): `u16 hp` left. `AO_CMD_UPDATE_ARMOR_GROUPS` (5): `u16` count of `string16 name, s16 rating`. `AO_CMD_SET_ANIMATION` (6): `v2f` frame range, `f32 fps`, `f32 blend`, `u8` (inverted: 0 loops), then from 5.17 a track id, `s32` priority and `f32` current frame (the client takes a negative frame as 0). A track id is `u16 n`: above 0 it is track number `n - 1`, and 0 is followed by a `string16` name (`readTrackIdentifier`, `writeTrackIdentifier`). Without those fields the track is number 0. `AO_CMD_ATTACH_TO` (8): `u16 parent` (0 detaches), `string16 bone`, `v3f position`, `v3f rotation`, and from 5.4 `u8 force_visible`.
  - `AO_CMD_SET_PHYSICS_OVERRIDE` (9), sent to the player's own object only (`PlayerSAO`): `f32 speed, jump, gravity`, then `u8 sneak, sneak_glitch, new_move` **inverted** (0 means true), then from 5.8 `f32 speed_climb, speed_crouch, liquid_fluidity, liquid_fluidity_smooth, liquid_sink, acceleration_default, acceleration_air`, and from 5.9 `f32 speed_fast, acceleration_fast, speed_walk`. Defaults are 1 (and sneak true, sneak glitch false, new move true). The client walks at `movement_speed_walk * speed_walk * speed`, jumps at `movement_speed_jump * jump`, and falls with `2 * movement_gravity * gravity` (`LocalPlayer::applyControl`, `ClientEnvironment::step`); `speed_fast`, `speed_climb`, `speed_crouch`, the liquid and acceleration multipliers are read but the library's walking does not use them yet.
  - `AO_CMD_SET_ANIMATION_SPEED` (12): `f32 fps`, then from 5.17 a track id. `AO_CMD_STOP_ANIMATION` (13, from 5.17): a track id. Both do nothing for a track that is not playing.
  - `AO_CMD_SET_TEXTURE_MOD` (2): `string16` modifier. `AO_CMD_SET_SPRITE` (3): `v2s16` first sprite, `u16 frame count`, `f32 seconds per frame`, `u8 column follows the view angle` (`LuaEntitySAO::generateSetSpriteCommand`).
  - `AO_CMD_SET_BONE_POSITION` (7): `string16 bone`, `v3f position`, `v3f rotation` (Euler degrees), then from protocol 44 `v3f scale`, `f32` glide seconds for position, rotation and scale, and `u8` bits 1, 2 and 4 for position, rotation and scale being absolute. Without the later fields position and rotation are absolute and the scale is 1.
  - `AO_CMD_SPAWN_INFANT` (11): `u16 child id`, `u8 child type`, sent in a parent's initialization messages for each attached child. The client only adds the id to the parent's list of children. 10 is obsolete and ignored.
- A message for an id the client does not know is ignored (`ClientEnvironment::processActiveObjectMessage`). A duplicate id in an add is refused. Removals are read before additions in the same packet. In release builds a `SerializationError` while reading init data or a message is logged and the object is still registered, which the library copies.
- The player list's init and add both only add names (the init does not clear the list first). The local player's own object arrives in the same way as everyone else's.
- Checked against a live 5.18.0 server: two clients each saw the other's player object (hp 20) and name in the list, and both disappeared when one left.

## Chat and commands

From `clientpackethandler.cpp` (`handleCommand_ChatMessage`), `client.cpp` (`sendChatMessage`, `canSendChatMessage`), `serverpackethandler.cpp`, `server.cpp` (`handleChat`, `SendChatMessage`), `chatmessage.h`, `util/string.h` and `builtin/game/chat.lua`.

| Message | Id | Layout |
|---|---|---|
| `TOSERVER_CHAT_MESSAGE` | `0x32` | one wide string (`u16` count of UTF-16 units, then the units), sent on channel 0, reliable |
| `TOCLIENT_CHAT_MESSAGE` | `0x2f` | `u8 version (1)`, `u8 type`, wide string sender, wide string message, `u64 timestamp` (Unix seconds) |

- The header comment for `TOCLIENT_CHAT_MESSAGE` leaves out the timestamp; `Server::SendChatMessage` writes it and the client reads it (a message too short to have one is an error). A client ignores, without reading further, a message whose version is not 1 or whose type is 4 or more.
- Types: 0 raw, 1 normal, 2 announce, 3 system. Ordinary chat is **raw with an empty sender**: `handleChat` broadcasts `ChatMessage(line)`, whose type defaults to raw, and `line` is already formatted by the server's Lua (`<name> text`). `core.chat_send_player` and `core.chat_send_all` also produce raw messages. System type is what `handleCommand_ChatMessage` uses for the server's own answer to the sender (for example a refused message).
- What the server does with a message (`handleChat`): strips escape sequences if `strip_color_codes` (default true); trims it; answers "You cannot send more messages. You are limited to N messages per 10 seconds." when over `chat_message_limit_per_10sec` (default 8) and kicks above `chat_message_limit_trigger_kick` (default 50); refuses over `chat_message_max_size` (default 500 characters); ignores an empty message; refuses a message with a newline ("Newlines are not permitted in chat messages"); lets mods eat it (`on_chat_message`); and without the `shout` privilege answers "-!- You don't have permission to shout." to the sender only. The client is not told any of these limits in advance.
- A **command** is a chat message beginning with `/`. Nothing in the protocol distinguishes it: the Lua chat handler matches `^/([^ ]+) *(.*)`, answers "-!- Empty command.", "-!- Invalid command: X", or "You don't have permission to run this command (missing privileges: ...)" through `chat_send_player`, and otherwise runs the command and sends its result the same way. So **a command's answer is an ordinary chat message** and nothing ties it to the command that caused it; commands that take time can answer after unrelated chat.
- Luanti's client paces what it sends (`sendChatMessage`): an allowance starting at 5, topped up by 10/8 = 1.25 per second up to 10, one spent per message; messages that do not fit wait in a queue of at most `max_out_chat_queue_size` (20). The library does the same, with the numbers configurable (`ChatLimits`). These are a little more generous than the server's default limit above.
- Escape sequences (`unescape_enriched`, `util/string.h`): the byte `0x1b` followed by `(` starts a sequence that runs to the next `)`, where a backslash makes the next character part of it; `0x1b` followed by any other character drops both; a trailing `0x1b` is dropped. Colors (`ESC (c@#rrggbb)`) and translations (`ESC (T@domain)` ... `ESC F` ... `ESC E`) use them, and Luanti's own log strips them the same way.

## Definitions

Read from `ItemDefManager::deSerialize`, `ItemDefinition::deSerialize`, `NodeDefManager::deSerialize`, `ContentFeatures::deSerialize`, `NodeBox::deSerialize`, `TileDef::deSerialize` (`itemdef.cpp`, `nodedef.cpp`), `ToolCapabilities::deSerialize`, `WearBarParams::deserialize` (`tool.cpp`), `TileAnimationParams::deSerialize` (`tileanimation.cpp`), `SoundSpec::deSerializeSimple` (`sound_spec.cpp`) and `Pointabilities::deSerialize` (`util/pointabilities.cpp`). The library handles protocol 51 and newer only. `canRead` below means "the sender wrote more bytes"; each item and node sits in its own `u16` string, so anything after the last known field is ignored.

A client does not have to parse these when they arrive. Each item and node sits in its own length-prefixed string with its name near the front (item: version, type, name; node: version, name), so a list of names can be built without reading the rest, and one entry parsed later when needed. The library does this by default (`LazyItemDefinitions`, `LazyNodeDefinitions`); on a synthetic set the size of a large server's (26 000 items, 24 000 nodes, 27 MB) indexing took about 45 ms and parsing everything about 565 ms in a release build, and looking up one entry about 0.2 ms. Luanti's client parses everything on receipt and treats a malformed entry as fatal; the library does that only with `Config::validate_definitions`.

**Item manager:** `u8 version (0)`, `u16 count`, that many `u16`-string-wrapped items, `u16 alias count`, that many `(string alias, string target)`. Aliases are followed one level only.

**Item** (version `u8 >= 6`): `u8 type` (0 none, 1 node, 2 craft, 3 tool; other reads as none), `string name`, `string description`, image (`string name`, tile animation) for inventory then wield, `v3f wield scale`, `i16 stack max`, `bool usable`, `bool liquids pointable`, a `u16` string holding tool capabilities (empty for none), groups (`u16 count`, `(string, i16)`), `string node placement prediction`, sound (place), sound (place failed), `f32 range`, `string palette image`, `color`, image (inventory overlay), image (wield overlay). Then, each only if more bytes follow: `string short description` (5.4); sound (use), sound (use in air) (5.7); `bool has place_param2`, `u8 place_param2` if set (5.8); `bool wallmounted rotate vertical`, three touch-interaction `u8`s (0 long dig/short place, 1 short dig/long place, 2 user; out of range keeps user), a `u16` string of pointabilities (empty for none), `bool has wear bar` then the wear bar (5.9).

**Tool capabilities** (`u8 version >= 4`): `f32 full punch interval`, `i16 max drop level`, `u32 group count`, per group `string name, i16 uses, i16 max level, u32 time count, (i16 level, f32 seconds)`; `u32 damage group count`, `(string, i16)`; `u16 punch attack uses` if version >= 5.

**Wear bar:** `u8 version (<= 1)`, `u8 blend (0 constant, 1 linear; else an error)`, `u16 stop count (0 is an error)`, per stop `f32 position (outside 0..1 is an error)` and `color`.

**Pointabilities:** `u8 version (0)`, then four maps (nodes, node groups, objects, object groups), each `u32 count` and `(string, u8)` with 0 pointable, 1 not, 2 blocking (other reads as pointable).

**Sound:** `string name, f32 gain, f32 pitch, f32 fade`. **Tile animation:** `u8 type`; 1 is `u16 aspect w, u16 aspect h, f32 length`, 2 is `u8 frames w, u8 frames h, f32 frame length`, anything else has no further fields.

**Node manager:** `u8 version (>= 1)`, `u16 count`, then one `u32`-length string (at most 64 MiB) containing, per node, `u16 id` and a `u16`-string-wrapped node. The server never sends ids 125 (unknown), 126 (air) or 127 (ignore), and the client keeps its own built-in versions of them. The client skips entries with those ids, with an empty name, or whose name was already given a different id.

**Node** (`u8 version >= 13`): `string name`, groups, `u8 param type` (1 light), `u8 param type 2` (0 to 14), `u8 draw type` (0 to 17; else normal), `string mesh`, `f32 visual scale`, `u8 6` then six tiles, six overlay tiles, `u8 6` then six special tiles, `u8 legacy alpha`, three `u8` color components, `string palette name`, `u8 waving`, `u8 connect sides`, `u16 count` of `u16` connected node ids, `color post effect`, `u8 leveled`, `bool light propagates`, `bool sunlight propagates`, `u8 light source` (clamped to 14), `bool ground content`, `bool walkable`, `u8 pointable`, `bool diggable`, `bool climbable`, `bool buildable to`, `bool rightclickable`, `u32 damage per second`, `u8 liquid type` (0 none, 1 flowing, 2 source), `string flowing alternative`, `string source alternative`, `u8 viscosity`, `bool renewable`, `u8 range`, `u8 drowning`, `bool floodable`, three node boxes (node, selection, collision), three sounds (footstep, dig, dug), `bool legacy facedir simple`, `bool legacy wallmounted`, `string dig prediction`. Then, each only if more bytes follow: `u8 leveled max` (5.3); `u8 alpha mode` (0 blend, 1 clip, else opaque) (5.4); `u8 move resistance`, `bool liquid move physics` (5.5); `bool post effect color shaded` (5.8). Without the alpha byte the legacy alpha decides: normal draw type gives opaque if 255 else clip; liquid types give opaque if 255 else blend; all others give clip if 255 else blend (`setAlphaFromLegacy`). Defaults when absent: leveled max 127, move resistance equal to viscosity, liquid move physics true for any liquid type.

**Tile** (`u8 version >= 6`): `string name`, tile animation, `u16 flags` (bit 0 backface culling, 1 tileable horizontal, 2 tileable vertical, 3 has color, 4 has scale, 5 has align style), then `u8 r, g, b` if has color, `u8 scale` if has scale, `u8 align style` (0 node, 1 world, 2 user defined; else node) if has align style.

**Node box** (`u8 version >= 6`): `u8 type`: 0 regular (nothing more), 1 fixed and 3 leveled (`u16 count`, then `v3f min, v3f max` each), 2 wallmounted (top, bottom, side boxes, each two `v3f`), 4 connected (fifteen box lists, each `u16 count` then boxes: fixed, connect top/bottom/front/left/back/right, disconnected top/bottom/front/left/back/right, disconnected, disconnected sides); anything else is regular.

Strings in these structures are bytes in Luanti and are read here as text with invalid UTF-8 replaced.

## Authentication

Mechanisms are bit flags: `NONE 0`, `LEGACY_PASSWORD 1`, `SRP 2`, `FIRST_SRP 4`.

### Registration (`FIRST_SRP`)

Client sends `TOSERVER_FIRST_SRP` (`0x50`): `string salt`, `string verifier`, `u8 is_empty` (1 if the password is empty). The salt is 16 random bytes and the verifier is `v = g^x mod N` (`util/auth.cpp`, `util/srp.cpp`).

### Login (`SRP` or `LEGACY_PASSWORD`)

Luanti uses a variant of SRP-6a (Tom Cocagne's `csrp`, `util/srp.cpp`):

- Group: the 2048-bit RFC 5054 group (`SRP_NG_2048`), generator `g = 2`. Hash: SHA-256.
- Names: `I` is the player name as given; `I_lower` is its lowercase.
- Password `P`: for `SRP` (`based_on = 1`) the raw password. For `LEGACY_PASSWORD` (`based_on = 0`) it is `base64(sha1(name + password))` with the name as given, or empty if the password is empty (`translate_password`). Luanti's `base64_encode` uses the standard alphabet but **does not pad with `=`**, and `sha1` is the raw 20-byte digest (`util/base64.cpp`, `util/hashing.cpp`).
- Big integers are written big-endian with no padding unless stated. `PAD(v)` means left-padded with zeros to the byte length of `N` (256).

| Value | Definition |
|---|---|
| `x` | `H(salt | H(I_lower ":" P))` |
| `a` | 32 random bytes |
| `A` | `g^a mod N` |
| `k` | `H(PAD(N) | PAD(g))` |
| `u` | `H(PAD(A) | PAD(B))` |
| `S` | `(B - k * g^x) ^ (a + u*x) mod N` |
| `K` | `H(S)`, with `S` unpadded |
| `M` | `H( (H(N) xor H(g)) | H(I) | salt | A | B | K )`, with `N`, `g`, `A`, `B` unpadded and `I` as given |
| `HAMK` | `H(A | M | K)` |

Messages:

1. C to S `TOSERVER_SRP_BYTES_A` (`0x51`): `string A`, `u8 based_on`.
2. S to C `TOCLIENT_SRP_BYTES_S_B` (`0x60`): `string salt`, `string B`.
3. The client computes nothing and aborts ("SRP-6a S_B safety check violation!") unless `B != 0` and `u != 0`, as plain integers; it also fails if `B` is longer than `N`, because `PAD` cannot fit it. The library is stricter and also rejects `B` that is a multiple of `N` and a zero shared secret. The server's matching check is `A mod N != 0`.
4. C to S `TOSERVER_SRP_BYTES_M` (`0x52`): `string M` (32 bytes).
5. S replies `TOCLIENT_AUTH_ACCEPT` or `TOCLIENT_ACCESS_DENIED`.

### How this was verified

- The formulas were read directly from `util/srp.cpp`, `util/auth.cpp` and `Client::startAuth`, not summarized.
- The library's output matches **Luanti's own `srp.cpp`** on known-answer vectors (verifier, `A`, `B`, `M`, `K`, `HAMK`), including cases where `A` or `B` has a leading zero byte, a mixed-case name, and an empty password. `tools/srp-oracle` regenerates them.
- Against a live Luanti 5.18.0 server, the library registered new accounts (`FIRST_SRP`, with mixed-case names and with an empty password), logged in to them with SRP and was accepted, and a wrong password was rejected with `WrongPassword` (the server logged `auth mechanism: SRP`).

The client-side `HAMK` is not sent on the wire; it is only useful for local checks. `LEGACY_PASSWORD` login follows the source and is covered by unit tests but has not been run against a real legacy account.

## Confirmed against a live server

Run on 2026-11-10 against a throwaway Luanti 5.18.0 server (the alternate source's Docker server and tests). Passing means the real server accepted what the library sent and answered as the source says:

- The first-contact packet (empty reliable original, channel 0, peer id 0, seqnum 65500) is accepted, and the server assigns a peer id.
- `TOSERVER_INIT` (serialization 29, protocols 37 to 54) is accepted, and the server answers with `TOCLIENT_HELLO` announcing protocol **54**.
- For a name with no account on a server with an empty `default_password`, the hello offers first-login registration (`FIRST_SRP`).
- Packet framing, reliable acks, the peer id exchange and the `Hello` layout all work end to end over real UDP.

- First-login registration (`TOSERVER_FIRST_SRP`), SRP login (`SRP_BYTES_A`, `S_B`, `SRP_BYTES_M`), `TOCLIENT_AUTH_ACCEPT`, `TOCLIENT_ACCESS_DENIED` for a wrong password, and sending `TOSERVER_INIT2` all work end to end.

- Joining through to `CLIENT_READY`, on 2026-11-10: the server's item and node definitions (about 145 KB and 250 KB decompressed) and a 567 file media announcement decoded; every media file requested over the protocol arrived and matched its announced SHA-1; `CLIENT_READY` was accepted and the server then sent further messages (commands `0x45`, `0x29` and `0x2a`) over the open link.
- `TOCLIENT_AUTH_ACCEPT`'s send interval is a raw `f32` (see "Payload encoding").
- Item and node definitions: all 530 items and 446 nodes of the test server's game decode, a sampled node has an item definition, and the typed values are sensible (for example `default:stone` is a normal-drawn node). The remaining unit-level behavior (older layouts, bad versions, truncation) is checked against hand-built blocks, since only the 5.18 layout can be produced by the live server.
- A second join with a media cache takes all 567 files from the cache and requests none.
- Map and player against the live test server: with a view range of 6 a client received over 200 blocks (about 145 distinct) of a real world and could read nodes by position (dirt, snow, stone, pine trees, with their names from the node definitions); `HP` arrived as three bytes (a `u16` and the flag), two `MOVE_PLAYER` messages of 20 bytes each placed the player at the spawn, and the client reported back with `PLAYERPOS`.
- Chat against the live test server: a sent line comes back to us as a raw message with an empty sender, `<name> text`; `/status` is answered by a raw message, `# Server: version: ...`; an unknown command is answered `-!- Invalid command: <name>`, with translation escape sequences around the parts (`ESC (T@__builtin)Invalid command: ESC F<name>ESC E ESC E`) that `unescape_enriched` removes; the server also sends a `*** <name> joined the game.` line and a status line to a client as it joins. The system-type message and the shout and rate-limit answers come from reading the source only.
- `TOSERVER_CLIENT_READY` can be sent without requesting any media: the server accepted it, and kept sending world messages afterward (`handleCommand_ClientReady` reads no media state, and the live test with `MediaPolicy::None` confirms it). Luanti's own client always waits for all of it; that is its choice, not a protocol requirement. Whether a particular server's mods behave well with a client that has no media is not something the protocol settles.
- Remote media is tested against a local HTTP server and a fake game server, not against Luanti: the test server in `docker/luanti-test` announces no remote media server, and `https` has not been exercised at all.
- The three messages the server sends with the content decode as described in "Content messages" from bytes captured off the live server: movement is Luanti's defaults (walk 4, fast 20, jump 6.5, gravity 9.81, and so on), time of day 8212 at speed 72, CSM flags 62 with range 0.

Not yet exercised against a real server: `LEGACY_PASSWORD` login.

## Confirmed against the survival server

Run on 2026-11-30 against the 5.18.0 `survival` server in `docker/luanti-test` (damage on, creative mode off) by `crates/ferris-luanti-session/tests/survival.rs`:

- Death: at 0 health the server shows the `__builtin:death` form, and answering it with `btn_respawn` and `quit` respawns the player with full health.
- Crafting: with a tree in the `craft` list the preview shows four planks, and a `Craft` action moves them to `craftresult` and uses the tree up.
- `USE` pointed at nothing, holding an apple, eats one and heals.
- Punching an entity (`START_DIGGING` pointed at the object) reaches its `on_punch`, with the wielded item.
- Right-clicking an entity (`PLACE` pointed at the object) reaches its `on_rightclick`.
- Digging stone with a wooden pickaxe in the computed time is accepted: the node is removed, cobble arrives and the tool wears.

## Chat command answers and the help form

- A refused command is answered `-!- Empty command.`, `-!- Invalid command: NAME`, `-!- Invalid command usage.`, or `You don't have permission to run this command (missing privileges: ...).`, as translatable text (`builtin/game/chat.lua`). The unknown-command and missing-privilege answers were seen on the 5.18.0 test server on 2026-11-30.
- `/help` with no parameters shows a player the form `__builtin:help_cmds` (`builtin/common/information_formspecs.lua`): a table `list` with columns color, depth, name and parameters; depth 0 rows are mods, and a command the player may run is colored `#7F7`. Sending `list` = `CHG:row:1` shows the form again with that row's description in a `textarea`. Walking all 52 rows of the test server worked on 2026-11-30.
- At the default log level the server logged neither the `/help` nor the row selections. A `verbose` server logs the command (`chat.lua`), and answering a form the server does not consider open is logged as a "possible exploitation attempt" (`Server::handleCommand_InventoryFields`). A mod may log anything.
- The form was also read in the 5.10.0 source, and walked on the 5.10.0 to 5.17.0 test servers on 2026-12-07.

## Node damage and drowning

The server applies both (`PlayerSAO::step`, `server/player_sao.cpp`); the client sends nothing for them.

- Node damage: once a second, the highest `damage_per_second` among the nodes at points from 0.1 above the feet up to 0.1 below the top of the collision box. The node stood on does not count.
- Drowning: every 2 s, a node with `drowning` above 0 at eye height takes a point of breath, and with no breath left that much health.
- Seen on the survival test server on 2026-11-30: teleporting into a node with `damage_per_second = 4` lost health. Drowning has not been watched live.

## Fall damage

The **client** decides it (`ClientEnvironment::step`) and reports it with `TOSERVER_DAMAGE` (`0x35`, `u16` points, channel 0, reliable); the server cannot know of a fall otherwise, and answers with the health.

- A stop of a fall that changes the vertical speed by more than 14 nodes/s hurts: `speed * factor - 14`, rounded.
- `factor` is `(1 + node/100) * (1 + player/100)` from the `fall_damage_add_percent` group of the node landed on and of the player's armor groups; landing on an object it is 1. An `immortal` armor group takes none.
- Seen on the survival test server on 2026-11-30: a fall of about 12 nodes was accepted and cost health, one under 5 nodes cost none.

## What attacks

- The server tells a hurt client its health and whether to show the effect (`TOCLIENT_HP`); no message names an attacker. Its log does for punches (`PlayerSAO::punch`), which a client cannot read.
- An entity's announcement carries its registered name (`LuaEntitySAO::getClientInitializationData`, 5.10.0 and 5.18.0). Seen live with the test mod's entities.

## Unverified

- Translation: The library reads no translation files (`.tr`, `.po`, `.mo`), so for a client whose language the server translates, the text the library sends back for a button differs from what Luanti would send. Not checked against a live server.
- Formspec elements that were not seen on a live server: tables, text lists, dropdowns, tab headers and scrollbars are tested against the layouts in Luanti's source, not against a game that uses them.
- Walking physics beyond what was seen: checked live on the test server (the alternate source's server tests) against flat ground (fall, walk), stepping up onto a placed block, sneaking at its edge (the body stopped at the block's edge plus 0.294, which is 0.49 of its width) and walking off it, climbing three ladders up and sneaking down, all without the server moving the player back; and the player's own eye height (1.47) and box (1.7 high) from its properties. Checked live in the test mod's arena, each beside a control and without the server moving the player back (and the server does move back a player who reports twenty nodes a second): sinking, diving and surfacing in a pool; sliding on ice; the rebound from a `bouncy = 80` floor; no jumping on a `disable_jump` floor; fast movement, flying and noclip once their privileges are granted; autojump up a one-node ledge; pitch movement while flying; a physics override of double speed; and being attached (seated on an object, carried three nodes when it moved, and let go). Not checked live: what the sneak glitch lets a player do (only that the override arrives), `disable_descend`, pitch movement while swimming. Nothing was compared with the real client's own distances or speeds. The acceleration, resistance and sneak rules above come from reading the source.
- Whether the server resends a block that was dropped while it was still being sent (`m_blocks_sending`).
- Using an item on a node or an object, and `ACTIVATE`: only `USE` pointed at nothing and punching an object were seen live (see "Confirmed against the survival server").
- The hotbar size. The server limits the selected slot to the player's hotbar item count (the `HUD_SET_PARAM` hotbar parameter, default 8), which the library does not read.
- Whether a `Move` that the server refuses is answered with an inventory (the handler marks the player's lists dirty to undo client prediction; not observed).
- The dig pool and the exact edge of the reach limit; and dig times in a non-creative game beyond one case (a wooden pickaxe on stone).
- A stack whose tool capabilities are overridden in its metadata (`tool_capabilities` key): the server uses it, the library does not.
- Punches: the layout comes from the 5.18.0 source and round-trips in tests, and punching an object was seen on a live server (the survival server). Seen on one (2026-11-30, the test mod's `/ft_model`): an entity with a child attached, and its texture modifier, sprite, bone override, animation tracks by number and name, a speed change and a stop. The older layouts (before 5.17, and bone positions before protocol 44) come from the source only.
- Mobs and dropped items: the test server has none, so only the test mod's plain entities were seen.
- Which messages the server sends right after an add (properties, armor groups) and how a client should order them against position updates beyond "in the order they arrive".
- Exactly how Luanti's client reports a payload that fails to decode: `Client::ReceiveAll` rethrows `SerializationError` and `PacketError` (release builds), which ends the client. the library's `Client` returns the error and disconnects.
- Which server username (original or lowercase) the server passes into its SRP verifier check.
- How the server moves a client to its active state.
- Whether the software float conversion matches IEEE-754 bits.
- Whether the client rejects a server protocol version outside the range it advertised (Luanti's client records it without checking; the library does the same).
