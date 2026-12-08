"""Both clients against a real server.

Skipped unless ``FERRIS_LUANTI_TEST_SERVER`` names the throwaway server from
``docker/luanti-test``, such as ``127.0.0.1:30010``. Only ever point this at a
throwaway server.
"""

import _thread
import asyncio
import math
import os
import threading
import time
from pathlib import Path

import pytest

import ferris_luanti

SERVER = os.environ.get("FERRIS_LUANTI_TEST_SERVER")
pytestmark = pytest.mark.skipif(not SERVER, reason="needs the Docker test server")


def name(prefix):
    return f"{prefix}{time.time_ns() % 100_000_000}"


def below(position):
    x, y, z = position
    return math.floor(x + 0.5), math.floor(y), math.floor(z + 0.5)


def land(bot):
    """Falls to the ground, and says which node is under the feet."""
    end = time.monotonic() + 60
    while time.monotonic() < end:
        position = bot.position()
        if position is not None:
            try:
                bot.walk(0.1)
            except ferris_luanti.Error:
                pass  # no map yet
            x, y, z = below((position[0], position[1] - 0.5, position[2]))
            node = bot.node((x, y, z))
            if node is not None and node["name"] != "air":
                return x, y, z
        bot.next_event(0.1)
    raise AssertionError("never landed")


def test_a_script_plays(tmp_path: Path):
    memory = {"url": f"sqlite:{tmp_path / 'memory.db'}", "name": "test", "save_changes_every": 0}
    with ferris_luanti.Client.login(
        SERVER, name("py"), "python", memory=memory, media_cache=tmp_path / "media"
    ) as bot:
        assert bot.state() == "Ready"
        x, y, z = land(bot)
        ground = bot.node((x, y, z))["name"]
        assert bot.node_definition(ground)
        assert bot.item_definition("default:pick_steel")["tool_capabilities"]
        assert Path(bot.media(bot.media_names()[0])["path"]).is_file()
        assert any(c["name"] == "ft_inventory" for c in bot.list_commands())
        assert "inputs" in bot.open_form(bot.inventory_formspec())

        there = (x + 3, y + 1, z)
        bot.go_to(there, 20)
        assert abs(bot.position()[0] - there[0]) < 0.5
        bot.flush_memory()
        assert bot.remembered_node((x, y, z))["name"] == ground

        walk = bot.start({"GoTo": {"to": {"x": x, "y": y + 1, "z": z}, "limit": 20}})
        assert bot.cancel(walk) == 1
        done = next(e for e in bot.events(timeout=10) if e.kind == "RequestDone")
        assert done.id == walk and done.error["error"] == "Canceled"

        # Ctrl+C while walking: the wait ends, and so does the walk
        bot.go_to((x, y + 1, z), 20)
        start = bot.position()[0]
        threading.Timer(0.4, _thread.interrupt_main).start()
        with pytest.raises(KeyboardInterrupt):
            bot.go_to((x + 8, y + 1, z), 30)
        stopped = bot.position()[0]
        assert start + 0.5 < stopped < x + 7
        time.sleep(1)
        assert bot.position()[0] - stopped < 0.5

        with pytest.raises(ferris_luanti.Error) as failed:
            bot.wield_item("default:mese")
        assert failed.value.error["Client"]["Action"]["NoItem"] == "default:mese"
    assert bot.closed
    with pytest.raises(ferris_luanti.Closed):
        bot.players()


def test_a_task_walks_while_another_listens():
    async def play():
        async with await ferris_luanti.AsyncClient.login(SERVER, name("aio"), "python") as bot:
            await asyncio.to_thread(land, Blocking(bot, asyncio.get_running_loop()))
            x, y, z = await bot.position()
            there = (math.floor(x) + 6, math.floor(y + 0.5), math.floor(z + 0.5))
            walk = asyncio.create_task(bot.go_to(there, 30))
            while (await bot.position())[0] < x + 1:
                await bot.next_event(0.05)
            walk.cancel()
            with pytest.raises(asyncio.CancelledError):
                await walk
            stopped = (await bot.position())[0]
            await asyncio.sleep(1)
            assert (await bot.position())[0] - stopped < 0.5
            assert (await bot.run_command("status"))["lines"]

    asyncio.run(asyncio.wait_for(play(), 90))


class Blocking:
    """The async client's methods, called from another thread."""

    def __init__(self, bot, loop):
        self.bot, self.loop = bot, loop

    def __getattr__(self, method):
        def call(*args):
            coroutine = getattr(self.bot, method)(*args)
            return asyncio.run_coroutine_threadsafe(coroutine, self.loop).result(30)

        return call
