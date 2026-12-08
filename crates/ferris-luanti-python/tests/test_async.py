"""The asyncio client."""

import asyncio
import json
import socket
import subprocess
import sys
import threading
from pathlib import Path

import pytest

import ferris_luanti


class FakeWorker:
    """Answers from another thread, as the native worker does."""

    def __init__(self):
        self.asked = []
        self.waiting = {}
        self.events = []
        self.notify = None
        self.closed_by_us = False

    def send(self, request, answered):
        id = len(self.asked) + 1
        self.asked.append(json.loads(request))
        self.waiting[id] = answered
        return id

    def answer(self, id, value, ok=True):
        thread = threading.Thread(target=self.waiting.pop(id), args=(ok, json.dumps(value)))
        thread.start()
        thread.join()

    def push(self, event):
        self.events.append(event)
        if self.notify:
            thread = threading.Thread(target=self.notify)
            thread.start()
            thread.join()

    def set_notify(self, notify):
        self.notify = notify

    def next_event(self, timeout):
        assert timeout == 0, "the loop must never be blocked"
        return self.events.pop(0) if self.events else ("timeout", None)

    def close(self):
        self.closed_by_us = True
        return 2


async def asked(worker, count):
    while len(worker.asked) < count:
        await asyncio.sleep(0)


def run(test):
    async def limited():
        await asyncio.wait_for(test(), 10)

    asyncio.run(limited())


def test_requests_are_answered_each_in_its_turn():
    async def test():
        worker = FakeWorker()
        bot = ferris_luanti.AsyncClient(worker)
        way = asyncio.create_task(bot.find_path((1, 2, 3)))
        players = asyncio.create_task(bot.players())
        await asked(worker, 2)
        worker.answer(2, ["sam"])
        assert await players == ["sam"]
        assert not way.done()
        worker.answer(1, [{"x": 1, "y": 2, "z": 3}])
        assert await way == [(1, 2, 3)]

    run(test)


def test_a_failure_is_raised():
    async def test():
        worker = FakeWorker()
        task = asyncio.create_task(ferris_luanti.AsyncClient(worker).respawn())
        await asked(worker, 1)
        worker.answer(1, {"message": "gone", "error": "Closed"}, ok=False)
        with pytest.raises(ferris_luanti.Closed, match="gone"):
            await task

    run(test)


def test_canceling_a_task_cancels_its_request():
    async def test():
        worker = FakeWorker()
        walk = asyncio.create_task(ferris_luanti.AsyncClient(worker).go_to((1, 2, 3), 30))
        await asked(worker, 1)
        walk.cancel()
        with pytest.raises(asyncio.CancelledError):
            await walk
        assert worker.asked[1] == {"Cancel": {"id": 1}}
        # the walk's own answer comes later, and bothers nobody
        worker.answer(1, {"message": "m", "error": "Canceled"}, ok=False)
        await asyncio.sleep(0)

    run(test)


def test_events_are_waited_for_without_blocking():
    async def test():
        worker = FakeWorker()
        bot = ferris_luanti.AsyncClient(worker)
        assert await bot.next_event(timeout=0.05) is None
        waiting = asyncio.create_task(bot.next_event())
        await asyncio.sleep(0.05)
        assert not waiting.done()
        worker.push(("event", '"Ready"'))
        assert (await waiting).kind == "Ready"
        worker.push(("event", '"Ready"'))
        worker.push(("ended", None))
        assert [event.kind async for event in bot.events()] == ["Ready"]

    run(test)


def test_leaving_the_block_leaves_the_server():
    async def test():
        worker = FakeWorker()
        async with ferris_luanti.AsyncClient(worker):
            pass
        assert worker.closed_by_us
        assert await ferris_luanti.AsyncClient(worker).close() == 2

    run(test)


def test_a_real_login_that_fails_raises():
    async def test():
        with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as silent:
            silent.bind(("127.0.0.1", 0))
            address = "127.0.0.1:%d" % silent.getsockname()[1]
            with pytest.raises(ferris_luanti.Error):
                await ferris_luanti.AsyncClient.login(address, "bot", "pw", join_timeout=0.5)

    run(test)


def test_the_type_stub_is_up_to_date():
    crate = Path(__file__).parent.parent
    checked = subprocess.run(
        [sys.executable, crate / "stubs.py", "--check"], capture_output=True, text=True
    )
    assert checked.returncode == 0, checked.stdout + checked.stderr
