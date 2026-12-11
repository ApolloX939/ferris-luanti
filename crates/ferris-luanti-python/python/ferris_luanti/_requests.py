"""A method for everything a client can be asked.

Shared by :class:`Client` and :class:`AsyncClient`: each method builds the
request and hands it to ``_ask``, which the two do in their own way.

Positions are ``(x, y, z)``; the ``{"x": .., "y": .., "z": ..}`` form that
answers have inside them is taken too. An answer that is nothing but a
position comes back as a tuple.

What is left out of a call is left out of the request, so the defaults are
the library's.
"""

# an answer is JSON, so only the annotations say what each one is
# mypy: disable-error-code="no-any-return"

from __future__ import annotations

import os
from typing import Any, Callable, Sequence, Union

#: Where something is: ``(x, y, z)`` or ``{"x": .., "y": .., "z": ..}``.
Position = Union["tuple[float, float, float]", "Sequence[float]", "dict[str, float]"]


def _at(position: Position) -> "dict[str, float]":
    if isinstance(position, dict):
        return position
    x, y, z = position
    return {"x": x, "y": y, "z": z}


def _tuple(position: "dict[str, Any] | None") -> "tuple[Any, Any, Any] | None":
    if position is None:
        return None
    return position["x"], position["y"], position["z"]


def _tuples(positions: "list[dict[str, Any]]") -> "list[Any]":
    return [_tuple(p) for p in positions]


def _given(**settings: Any) -> "dict[str, Any]":
    return {name: value for name, value in settings.items() if value is not None}


def _region(region: "dict[str, Any] | None") -> "dict[str, Any] | None":
    if region is None:
        return None
    return {**region, "min": _at(region["min"]), "max": _at(region["max"])}


def _path_options(
    max_visited: "int | None",
    max_drop: "int | None",
    body_height: "int | None",
    diagonals: "bool | None",
    avoid_liquid: "bool | None",
    avoid_hazards: "bool | None",
) -> "dict[str, Any]":
    return _given(
        max_visited=max_visited,
        max_drop=max_drop,
        body_height=body_height,
        diagonals=diagonals,
        avoid_liquid=avoid_liquid,
        avoid_hazards=avoid_hazards,
    )


def _same(answer: Any) -> Any:
    return answer


class Requests:
    """What a client can be asked."""

    def _ask(self, request: Any, convert: "Callable[[Any], Any]" = _same) -> Any:
        raise NotImplementedError

    # chat and commands

    def send_chat(self, text: str) -> None:
        """Says something."""
        return self._ask({"SendChat": {"text": text}})

    def send_command(self, command: str, args: str = "") -> None:
        """Sends a chat command without waiting for its answer."""
        return self._ask({"SendCommand": {"command": command, "args": args}})

    def run_command(
        self,
        command: str,
        args: str = "",
        *,
        quiet: "float | None" = None,
        limit: "float | None" = None,
    ) -> "dict[str, Any]":
        """Sends a chat command and collects its answer, ``{"lines": [...],
        "failure": ...}``. It is complete after ``quiet`` seconds with no
        further line, and waited for at most ``limit`` seconds."""
        timing = _given(quiet=quiet, limit=limit)
        return self._ask(
            {"RunCommand": {"command": command, "args": args, "timing": timing}}
        )

    def list_commands(
        self, *, quiet: "float | None" = None, limit: "float | None" = None
    ) -> "list[dict[str, Any]]":
        """Every command the server's ``/help`` lists."""
        timing = _given(quiet=quiet, limit=limit)
        return self._ask({"ListCommands": {"timing": timing}})

    # moving and looking

    def set_position(self, position: Position) -> None:
        """Puts the player somewhere, ending any walk."""
        return self._ask({"SetPosition": {"position": _at(position)}})

    def walk(
        self,
        dt: float,
        *,
        heading: "float | None" = None,
        speed: "float | None" = None,
        jump: "bool | None" = None,
        sneak: "bool | None" = None,
        aux1: "bool | None" = None,
        fast_move: "bool | None" = None,
        free_move: "bool | None" = None,
    ) -> None:
        """Moves for ``dt`` seconds as a player's client would, with gravity
        and collision. Call it about every tenth of a second. With no speed
        the player stands, or falls."""
        steering = _given(
            heading=heading,
            speed=speed,
            jump=jump,
            sneak=sneak,
            aux1=aux1,
            fast_move=fast_move,
            free_move=free_move,
        )
        return self._ask({"Walk": {"input": steering, "dt": dt}})

    def find_path(
        self,
        to: Position,
        *,
        memory: "dict[str, Any] | None" = None,
        max_visited: "int | None" = None,
        max_drop: "int | None" = None,
        body_height: "int | None" = None,
        diagonals: "bool | None" = None,
        avoid_liquid: "bool | None" = None,
        avoid_hazards: "bool | None" = None,
    ) -> "list[tuple[int, int, int]]":
        """A way on foot to a node. ``memory``, ``{"min": .., "max": ..}`` in
        map blocks, also goes by what long-term memory holds there."""
        options = _path_options(
            max_visited,
            max_drop,
            body_height,
            diagonals,
            avoid_liquid,
            avoid_hazards,
        )
        request = {"to": _at(to), "options": options, "memory": _region(memory)}
        return self._ask({"FindPath": request}, _tuples)

    def walk_path(self, path: "Sequence[Position]", limit: float) -> None:
        """Walks a path, taking at most ``limit`` seconds."""
        steps = [_at(p) for p in path]
        return self._ask({"WalkPath": {"path": steps, "limit": limit}})

    def go_to(
        self,
        to: Position,
        limit: float,
        *,
        max_visited: "int | None" = None,
        max_drop: "int | None" = None,
        body_height: "int | None" = None,
        diagonals: "bool | None" = None,
        avoid_liquid: "bool | None" = None,
        avoid_hazards: "bool | None" = None,
    ) -> None:
        """Finds a way to a node and walks it, taking at most ``limit``
        seconds."""
        options = _path_options(
            max_visited,
            max_drop,
            body_height,
            diagonals,
            avoid_liquid,
            avoid_hazards,
        )
        return self._ask(
            {"GoTo": {"to": _at(to), "options": options, "limit": limit}}
        )

    def set_look(self, pitch: float, yaw: float) -> None:
        """Turns the player's head."""
        return self._ask({"SetLook": {"pitch": pitch, "yaw": yaw}})

    def look_at(self, pos: Position) -> None:
        """Looks at a node."""
        return self._ask({"LookAt": {"pos": _at(pos)}})

    def set_view_range(self, blocks: int) -> None:
        """How far, in map blocks, the server is to send the world."""
        return self._ask({"SetViewRange": {"blocks": blocks}})

    def set_held_keys(
        self,
        *,
        up: "bool | None" = None,
        down: "bool | None" = None,
        left: "bool | None" = None,
        right: "bool | None" = None,
        jump: "bool | None" = None,
        aux1: "bool | None" = None,
        sneak: "bool | None" = None,
        dig: "bool | None" = None,
        place: "bool | None" = None,
        zoom: "bool | None" = None,
    ) -> None:
        """The keys the server is to see held. Those not given are not."""
        keys = _given(
            up=up,
            down=down,
            left=left,
            right=right,
            jump=jump,
            aux1=aux1,
            sneak=sneak,
            dig=dig,
            place=place,
            zoom=zoom,
        )
        return self._ask({"SetHeldKeys": {"keys": keys}})

    # interaction

    def set_wield_index(self, slot: int) -> None:
        """Selects a hotbar slot, from 0."""
        return self._ask({"SetWieldIndex": {"slot": slot}})

    def wield_item(self, item: str) -> int:
        """Takes an item in hand, and says which hotbar slot it is in."""
        return self._ask({"WieldItem": {"item": item}})

    def interact(self, action: str, pointed: Any = None) -> None:
        """The bare interaction: ``action`` such as ``"Use"``, on ``pointed``,
        which is ``{"Node": {"under": .., "above": ..}}``, ``{"Object": id}``
        or nothing."""
        pointed = "Nothing" if pointed is None else pointed
        return self._ask({"Interact": {"action": action, "pointed": pointed}})

    def dig(self, pos: Position) -> "dict[str, Any]":
        """Digs a node, taking as long as the held tool needs. Gives the
        digging's particulars; the digging goes on after this returns."""
        return self._ask({"Dig": {"pos": _at(pos)}})

    def start_digging(self, pos: Position, above: Position) -> None:
        """Starts digging a node, from the side of ``above``."""
        return self._ask(
            {"StartDigging": {"pos": _at(pos), "above": _at(above)}}
        )

    def finish_digging(self, pos: Position, above: Position) -> None:
        """Says a node has been dug."""
        return self._ask(
            {"FinishDigging": {"pos": _at(pos), "above": _at(above)}}
        )

    def stop_digging(self) -> None:
        """Gives up digging."""
        return self._ask("StopDigging")

    def place(
        self, under: Position, above: Position, *, sneaking: bool = False
    ) -> None:
        """Places the held node at ``above``, against ``under``."""
        request = {"under": _at(under), "above": _at(above), "sneaking": sneaking}
        return self._ask({"Place": request})

    def punch_node(self, pos: Position) -> None:
        """Punches a node."""
        return self._ask({"PunchNode": {"pos": _at(pos)}})

    def right_click(self, pos: Position) -> None:
        """Right-clicks a node, as to open a door."""
        return self._ask({"RightClick": {"pos": _at(pos)}})

    def punch(self, object_id: int) -> None:
        """Punches an object."""
        return self._ask({"Punch": {"object_id": object_id}})

    def interact_object(self, object_id: int) -> None:
        """Right-clicks an object."""
        return self._ask({"InteractObject": {"object_id": object_id}})

    def use_item(self, pointed: Any = None, *, sneaking: bool = False) -> None:
        """Uses the held item, on ``pointed`` as :meth:`interact` takes it."""
        pointed = "Nothing" if pointed is None else pointed
        return self._ask({"UseItem": {"pointed": pointed, "sneaking": sneaking}})

    def activate(self) -> None:
        """Right-clicks at nothing with the held item."""
        return self._ask("Activate")

    def respawn(self) -> None:
        """Comes back after dying."""
        return self._ask("Respawn")

    # inventories

    def inventory_action(self, action: "dict[str, Any]") -> None:
        """A move, drop or craft in the library's own form."""
        return self._ask({"InventoryAction": {"action": action}})

    def move_items(
        self,
        count: int,
        from_list: str,
        from_index: int,
        to_list: str,
        to_index: int,
    ) -> None:
        """Moves items within the player's inventory; a count of 0 is all of
        the stack."""
        request = {
            "count": count,
            "from_list": from_list,
            "from_index": from_index,
            "to_list": to_list,
            "to_index": to_index,
        }
        return self._ask({"MoveItems": request})

    def drop_items(self, count: int, from_list: str, from_index: int) -> None:
        """Drops items from the player's inventory."""
        request = {"count": count, "from_list": from_list, "from_index": from_index}
        return self._ask({"DropItems": request})

    def craft(self, count: int) -> None:
        """Crafts what is in the crafting grid, that many times."""
        return self._ask({"Craft": {"count": count}})

    # forms

    def open_form(self, formspec: str) -> "dict[str, Any]":
        """A form's fields and buttons, from its formspec."""
        return self._ask({"OpenForm": {"formspec": formspec}})

    def answer_form(
        self, formname: str, formspec: str, steps: "list[Any]"
    ) -> "list[dict[str, Any]]":
        """Answers a form as a player would, step by step, such as
        ``[{"SetText": {"name": "n", "text": "x"}}, {"Press": {"button":
        "ok"}}]``. A step that cannot be done sends nothing at all."""
        request = {"formname": formname, "formspec": formspec, "steps": steps}
        return self._ask({"AnswerForm": request})

    def answer_node_form(
        self, pos: Position, steps: "list[Any]", *, formname: str = ""
    ) -> "list[dict[str, Any]]":
        """Answers the form of a node, such as a sign's."""
        request = {"pos": _at(pos), "formname": formname, "steps": steps}
        return self._ask({"AnswerNodeForm": request})

    def send_form_fields(self, formname: str, fields: "dict[str, str]") -> None:
        """Sends the fields of a form as they are."""
        request = {"formname": formname, "answer": {"fields": fields}}
        return self._ask({"SendFormFields": request})

    def send_node_fields(
        self, pos: Position, fields: "dict[str, str]", *, formname: str = ""
    ) -> None:
        """Sends fields to a node as they are."""
        request = {"pos": _at(pos), "formname": formname, "answer": {"fields": fields}}
        return self._ask({"SendNodeFields": request})

    def inventory_formspec(self) -> "str | None":
        """The form the player's inventory shows."""
        return self._ask("InventoryFormspec")

    def formspec_prepend(self) -> str:
        """What the server puts before every formspec."""
        return self._ask("FormspecPrepend")

    # the world

    def node(self, pos: Position) -> "dict[str, Any] | None":
        """The node there, ``{"name": .., "content": .., "param1": ..,
        "param2": ..}``, or ``None`` if its block is not loaded."""
        return self._ask({"Node": {"pos": _at(pos)}})

    def node_metadata(self, pos: Position) -> "dict[str, Any] | None":
        """What a node carries besides, such as a chest's inventory."""
        return self._ask({"NodeMetadata": {"pos": _at(pos)}})

    def loaded_blocks(self) -> "list[tuple[int, int, int]]":
        """The map blocks that are loaded."""
        return self._ask("LoadedBlocks", _tuples)

    def block(self, pos: Position) -> "dict[str, Any] | None":
        """A whole map block, by its position in blocks."""
        return self._ask({"Block": {"pos": _at(pos)}})

    def node_names(self) -> "list[dict[str, Any]]":
        """Every node the server defines, with its content id."""
        return self._ask("NodeNames")

    def item_names(self) -> "list[str]":
        """Every item the server defines."""
        return self._ask("ItemNames")

    def node_definition(self, name: str) -> "dict[str, Any] | None":
        """What the server says a node is."""
        return self._ask({"NodeDefinition": {"name": name}})

    def item_definition(self, name: str) -> "dict[str, Any] | None":
        """What the server says an item is, tool capabilities included."""
        return self._ask({"ItemDefinition": {"name": name}})

    def hazard_at(self, pos: Position) -> "dict[str, Any] | None":
        """The damage or drowning of the node there."""
        return self._ask({"HazardAt": {"pos": _at(pos)}})

    def distance_to_node(self, pos: Position) -> "float | None":
        """How far a node is from the player's eyes."""
        return self._ask({"DistanceToNode": {"pos": _at(pos)}})

    def in_reach(self, pos: Position) -> "bool | None":
        """Whether a node can be reached."""
        return self._ask({"InReach": {"pos": _at(pos)}})

    def dig_params(self, pos: Position) -> "dict[str, Any]":
        """How digging a node with the held item would go."""
        return self._ask({"DigParams": {"pos": _at(pos)}})

    # objects and players

    def objects(self) -> "list[dict[str, Any]]":
        """Every object the client knows of."""
        return self._ask("Objects")

    def object(self, id: int) -> "dict[str, Any] | None":
        """One object."""
        return self._ask({"Object": {"id": id}})

    def object_position(self, id: int) -> "tuple[float, float, float] | None":
        """Where an object is, allowing for what it is attached to."""
        return self._ask({"ObjectPosition": {"id": id}}, _tuple)

    def player_object(self, name: str) -> "dict[str, Any] | None":
        """The object of a player in sight."""
        return self._ask({"PlayerObject": {"name": name}})

    def players(self) -> "list[str]":
        """Who is on the server."""
        return self._ask("Players")

    def dropped_items(
        self, near: Position, radius: float
    ) -> "list[dict[str, Any]]":
        """The items lying within ``radius`` nodes of a point."""
        return self._ask({"DroppedItems": {"near": _at(near), "radius": radius}})

    # the player

    def player(self) -> "dict[str, Any]":
        """The player: position, health, breath, privileges and so on."""
        return self._ask("Player")

    def position(self) -> "tuple[float, float, float] | None":
        """Where the player is, once the server has said."""
        return self._ask("Player", lambda player: _tuple(player["position"]))

    def status(self) -> "dict[str, Any]":
        """Reach, wielded item, hotbar size, physics and the like."""
        return self._ask("Status")

    def state(self) -> Any:
        """Where the session is, such as ``"Ready"``."""
        return self._ask("State")

    def inventory(self, location: Any = "CurrentPlayer") -> "dict[str, Any] | None":
        """An inventory: the player's, a node's (give its position) or one
        such as ``{"Detached": "name"}``."""
        if isinstance(location, (tuple, list)):
            location = {"NodeMeta": _at(location)}
        return self._ask({"Inventory": {"location": location}})

    def detached_inventories(self) -> "list[str]":
        """The names of the detached inventories the server has sent."""
        return self._ask("DetachedInventories")

    # long-term memory

    def flush_memory(self) -> None:
        """Writes to long-term memory what is waiting to be written."""
        return self._ask("FlushMemory")

    def remembered_node(self, pos: Position) -> "dict[str, Any] | None":
        """The node last seen there."""
        return self._ask({"RememberedNode": {"pos": _at(pos)}})

    def remembered_block(self, pos: Position) -> "dict[str, Any] | None":
        """A map block as last seen, by its position in blocks."""
        return self._ask({"RememberedBlock": {"pos": _at(pos)}})

    def remembered_blocks(
        self, min: Position, max: Position, seen_since: int = 0
    ) -> "list[dict[str, Any]]":
        """Which blocks of a region are remembered."""
        region = {"min": _at(min), "max": _at(max), "seen_since": seen_since}
        return self._ask({"RememberedBlocks": {"region": region}})

    def remembered_inventory(self, pos: Position) -> "dict[str, Any] | None":
        """The inventory last seen in a node."""
        return self._ask({"RememberedInventory": {"pos": _at(pos)}})

    def find_remembered_items(self, name: str) -> "list[dict[str, Any]]":
        """Where an item was last seen in a node's inventory."""
        return self._ask({"FindRememberedItems": {"name": name}})

    # media

    def media_names(self) -> "list[str]":
        """The media files that have arrived."""
        return self._ask("MediaNames")

    def media(self, name: str) -> "dict[str, Any] | None":
        """A media file's SHA-1 and its path in the cache folder."""
        return self._ask({"Media": {"name": name}})

    # screenshots

    def screenshot(
        self,
        path: "str | os.PathLike[str]",
        *,
        view: "str | None" = None,
        light: "str | None" = None,
        hud: "bool | None" = None,
        width: "int | None" = None,
        height: "int | None" = None,
    ) -> None:
        """Saves a picture of what the client sees as a PNG file. The login
        must have a ``media_cache`` folder, where the textures and models are
        read from. ``view`` is ``"FirstPerson"`` (the default) or
        ``"ThirdPerson"``, ``light`` is ``"Server"`` (the default) or
        ``"Full"``, ``hud=False`` leaves out the player's screen, and the size
        is 960 by 600 pixels unless said otherwise."""
        options = _given(
            view=view, light=light, hud=hud, width=width, height=height
        )
        return self._ask({"Screenshot": {"path": os.fspath(path), **options}})

    # viewers

    def accept_viewers(
        self, *, address: "str | None" = None, token: "str | None" = None
    ) -> "dict[str, str]":
        """Starts accepting viewers, in place of any accepted before, and
        says where they connect and what they must give:
        ``{"address": "127.0.0.1:5000", "token": "..."}``. Without an
        ``address`` only viewers on this computer get in, at a port the
        system picks; without a ``token`` one is made. Viewers are never sent
        the server password."""
        return self._ask(
            {"AcceptViewers": _given(address=address, token=token)}
        )

    def activity(self, text: str) -> None:
        """Tells viewers what the bot is doing, in the program's words."""
        return self._ask({"Activity": {"text": text}})

    def allow_control(self, allowed: bool = True) -> None:
        """Allows a viewer to take control of the bot, or turns that off,
        which takes it from whoever has it. It is off until allowed, and off
        again after :meth:`accept_viewers`. Without viewers accepted it does
        nothing."""
        return self._ask({"AllowControl": {"allowed": allowed}})

    def pointed(
        self, *, pitch: "float | None" = None, yaw: "float | None" = None
    ) -> "dict[str, Any] | None":
        """What the player points at, or None for nothing: ``thing`` is
        ``{"Node": {"under": ..., "above": ...}}`` or ``{"Object": id}``, and
        ``boxes`` is where an outline around it goes. ``pitch`` and ``yaw``
        ask for another look than the player's."""
        return self._ask({"Pointed": _given(pitch=pitch, yaw=yaw)})

    # long requests

    def cancel(self, id: "int | None" = None) -> int:
        """Gives up the walk or command with this ``id``, or all of them.
        Says how many were given up."""
        return self._ask({"Cancel": {"id": id}})
