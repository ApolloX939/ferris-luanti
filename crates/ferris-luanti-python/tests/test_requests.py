"""Each method asks for what it says, in a form the Rust side reads."""

import json

import pytest

import ferris_luanti
from ferris_luanti import _native


class Recorder:
    """A worker that keeps what was asked, after Rust has read it."""

    def __init__(self, answer=None):
        self.asked = []
        self.answer = answer

    def request(self, request):
        _native.check(request)
        self.asked.append(json.loads(request))
        return True, json.dumps(self.answer)


def at(x, y, z):
    return {"x": x, "y": y, "z": z}


A, B = (1, 2, 3), (4, 5, 6)
AT, BT = at(1, 2, 3), at(4, 5, 6)
STEPS = [{"Press": {"button": "ok"}}]
REGION = {"min": AT, "max": BT}

# the method, what it is given, and what it must ask
CALLS = [
    ("send_chat", ("hi",), {}, {"SendChat": {"text": "hi"}}),
    ("send_command", ("me", "waves"), {}, {"SendCommand": {"command": "me", "args": "waves"}}),
    ("run_command", ("status",), {}, {"RunCommand": {"command": "status", "args": "", "timing": {}}}),
    ("run_command", ("a",), {"limit": 3.0}, {"RunCommand": {"command": "a", "args": "", "timing": {"limit": 3.0}}}),
    ("list_commands", (), {"quiet": 0.5}, {"ListCommands": {"timing": {"quiet": 0.5}}}),
    ("set_position", ((1.5, 2, 3),), {}, {"SetPosition": {"position": at(1.5, 2, 3)}}),
    ("walk", (0.1,), {"heading": 90, "speed": 1, "jump": True}, {"Walk": {"input": {"heading": 90, "speed": 1, "jump": True}, "dt": 0.1}}),
    ("find_path", (A,), {}, {"FindPath": {"to": AT, "options": {}, "memory": None}}),
    ("find_path", (AT,), {"max_drop": 1, "memory": {"min": A, "max": B}}, {"FindPath": {"to": AT, "options": {"max_drop": 1}, "memory": REGION}}),
    ("walk_path", ([A, B], 20), {}, {"WalkPath": {"path": [AT, BT], "limit": 20}}),
    ("go_to", (A, 20), {"diagonals": False}, {"GoTo": {"to": AT, "options": {"diagonals": False}, "limit": 20}}),
    ("set_look", (10, 20), {}, {"SetLook": {"pitch": 10, "yaw": 20}}),
    ("look_at", (A,), {}, {"LookAt": {"pos": AT}}),
    ("set_view_range", (2,), {}, {"SetViewRange": {"blocks": 2}}),
    ("set_held_keys", (), {"sneak": True}, {"SetHeldKeys": {"keys": {"sneak": True}}}),
    ("set_wield_index", (3,), {}, {"SetWieldIndex": {"slot": 3}}),
    ("wield_item", ("default:dirt",), {}, {"WieldItem": {"item": "default:dirt"}}),
    ("interact", ("Use",), {}, {"Interact": {"action": "Use", "pointed": "Nothing"}}),
    ("interact", ("Place", {"Object": 4}), {}, {"Interact": {"action": "Place", "pointed": {"Object": 4}}}),
    ("dig", (A,), {}, {"Dig": {"pos": AT}}),
    ("start_digging", (A, B), {}, {"StartDigging": {"pos": AT, "above": BT}}),
    ("finish_digging", (A, B), {}, {"FinishDigging": {"pos": AT, "above": BT}}),
    ("stop_digging", (), {}, "StopDigging"),
    ("place", (A, B), {}, {"Place": {"under": AT, "above": BT, "sneaking": False}}),
    ("punch_node", (A,), {}, {"PunchNode": {"pos": AT}}),
    ("right_click", (A,), {}, {"RightClick": {"pos": AT}}),
    ("punch", (4,), {}, {"Punch": {"object_id": 4}}),
    ("interact_object", (4,), {}, {"InteractObject": {"object_id": 4}}),
    ("use_item", (), {"sneaking": True}, {"UseItem": {"pointed": "Nothing", "sneaking": True}}),
    ("activate", (), {}, "Activate"),
    ("inventory_action", ({"Drop": {"count": 1, "from": "CurrentPlayer", "from_list": "main", "from_index": 0}},), {}, None),
    ("move_items", (1, "main", 0, "craft", 2), {}, {"MoveItems": {"count": 1, "from_list": "main", "from_index": 0, "to_list": "craft", "to_index": 2}}),
    ("drop_items", (1, "main", 0), {}, {"DropItems": {"count": 1, "from_list": "main", "from_index": 0}}),
    ("craft", (1,), {}, {"Craft": {"count": 1}}),
    ("respawn", (), {}, "Respawn"),
    ("open_form", ("size[1,1]",), {}, {"OpenForm": {"formspec": "size[1,1]"}}),
    ("answer_form", ("a:b", "size[1,1]", STEPS), {}, {"AnswerForm": {"formname": "a:b", "formspec": "size[1,1]", "steps": STEPS}}),
    ("answer_node_form", (A, STEPS), {}, {"AnswerNodeForm": {"pos": AT, "formname": "", "steps": STEPS}}),
    ("send_form_fields", ("a:b", {"k": "v"}), {}, {"SendFormFields": {"formname": "a:b", "answer": {"fields": {"k": "v"}}}}),
    ("send_node_fields", (A, {"k": "v"}), {}, {"SendNodeFields": {"pos": AT, "formname": "", "answer": {"fields": {"k": "v"}}}}),
    ("node", (A,), {}, {"Node": {"pos": AT}}),
    ("node_metadata", (A,), {}, {"NodeMetadata": {"pos": AT}}),
    ("loaded_blocks", (), {}, "LoadedBlocks"),
    ("block", (A,), {}, {"Block": {"pos": AT}}),
    ("node_names", (), {}, "NodeNames"),
    ("item_names", (), {}, "ItemNames"),
    ("node_definition", ("a:b",), {}, {"NodeDefinition": {"name": "a:b"}}),
    ("item_definition", ("a:b",), {}, {"ItemDefinition": {"name": "a:b"}}),
    ("hazard_at", (A,), {}, {"HazardAt": {"pos": AT}}),
    ("objects", (), {}, "Objects"),
    ("object", (4,), {}, {"Object": {"id": 4}}),
    ("object_position", (4,), {}, {"ObjectPosition": {"id": 4}}),
    ("player_object", ("sam",), {}, {"PlayerObject": {"name": "sam"}}),
    ("players", (), {}, "Players"),
    ("dropped_items", (A, 2.5), {}, {"DroppedItems": {"near": AT, "radius": 2.5}}),
    ("inventory", (), {}, {"Inventory": {"location": "CurrentPlayer"}}),
    ("inventory", (A,), {}, {"Inventory": {"location": {"NodeMeta": AT}}}),
    ("inventory", ({"Detached": "bag"},), {}, {"Inventory": {"location": {"Detached": "bag"}}}),
    ("detached_inventories", (), {}, "DetachedInventories"),
    ("status", (), {}, "Status"),
    ("inventory_formspec", (), {}, "InventoryFormspec"),
    ("formspec_prepend", (), {}, "FormspecPrepend"),
    ("distance_to_node", (A,), {}, {"DistanceToNode": {"pos": AT}}),
    ("in_reach", (A,), {}, {"InReach": {"pos": AT}}),
    ("dig_params", (A,), {}, {"DigParams": {"pos": AT}}),
    ("flush_memory", (), {}, "FlushMemory"),
    ("remembered_node", (A,), {}, {"RememberedNode": {"pos": AT}}),
    ("remembered_block", (A,), {}, {"RememberedBlock": {"pos": AT}}),
    ("remembered_blocks", (A, B), {}, {"RememberedBlocks": {"region": {"min": AT, "max": BT, "seen_since": 0}}}),
    ("remembered_inventory", (A,), {}, {"RememberedInventory": {"pos": AT}}),
    ("find_remembered_items", ("a:b",), {}, {"FindRememberedItems": {"name": "a:b"}}),
    ("media_names", (), {}, "MediaNames"),
    ("screenshot", ("view.png",), {}, {"Screenshot": {"path": "view.png"}}),
    (
        "screenshot",
        ("view.png",),
        {"view": "ThirdPerson", "light": "Full", "hud": False, "width": 64},
        {
            "Screenshot": {
                "path": "view.png",
                "view": "ThirdPerson",
                "light": "Full",
                "hud": False,
                "width": 64,
            }
        },
    ),
    ("media", ("a.png",), {}, {"Media": {"name": "a.png"}}),
    ("accept_viewers", (), {}, {"AcceptViewers": {}}),
    ("accept_viewers", (), {"address": "127.0.0.1:30500", "token": "t"}, {"AcceptViewers": {"address": "127.0.0.1:30500", "token": "t"}}),
    ("activity", ("mining",), {}, {"Activity": {"text": "mining"}}),
    ("allow_control", (), {}, {"AllowControl": {"allowed": True}}),
    ("allow_control", (False,), {}, {"AllowControl": {"allowed": False}}),
    ("pointed", (), {}, {"Pointed": {}}),
    ("pointed", (), {"pitch": 10.0, "yaw": 20.0}, {"Pointed": {"pitch": 10.0, "yaw": 20.0}}),
    ("player", (), {}, "Player"),
    ("state", (), {}, "State"),
    ("cancel", (3,), {}, {"Cancel": {"id": 3}}),
]


@pytest.mark.parametrize("method,args,kwargs,expected", CALLS, ids=[c[0] for c in CALLS])
def test_a_method_asks_what_it_says(method, args, kwargs, expected):
    # these turn what comes back into tuples, so it has to be a list
    worker = Recorder([] if method in ("find_path", "loaded_blocks") else None)
    getattr(ferris_luanti.Client(worker), method)(*args, **kwargs)
    (asked,) = worker.asked
    if expected is None:
        expected = {"InventoryAction": {"action": args[0]}}
    assert asked == expected


def test_every_request_has_a_method():
    with pytest.raises(_native.NativeError) as refused:
        _native.check('"Nope"')
    listed = str(refused.value).split("expected one of ")[1].split(" at line")[0]
    every = {name.strip(" `\\") for name in listed.split(",")}

    asked = {c[3] if isinstance(c[3], str) else next(iter(c[3] or {"InventoryAction": 0})) for c in CALLS}
    # leaving is `close`
    assert every - asked == {"Disconnect"}


def test_positions_alone_come_back_as_tuples():
    def answering(value):
        return ferris_luanti.Client(Recorder(value))

    assert answering([AT, BT]).find_path(A) == [A, B]
    assert answering([AT]).loaded_blocks() == [A]
    assert answering(AT).object_position(4) == A
    assert answering(None).object_position(4) is None
    assert answering({"position": AT}).position() == A
    assert answering({"position": None}).position() is None
