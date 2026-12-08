"""The asyncio client.

Its types are in ``_aio.pyi``, which ``stubs.py`` writes from this file and
``_requests.py``.
"""

from __future__ import annotations

import asyncio
import json
import os
from typing import Any, AsyncIterator, Callable, overload

from . import _native
from ._client import answer_of, login_json
from ._errors import Closed, Error
from ._events import Event
from ._requests import Requests, _same


def _settle(answered: "asyncio.Future[Any]", ok: bool, text: str) -> None:
    # nobody waits for a canceled one
    if not answered.done():
        answered.set_result((ok, text))


def _from_thread(
    loop: asyncio.AbstractEventLoop, call: "Callable[..., None]"
) -> "Callable[..., None]":
    """``call``, made on the loop from any thread."""

    def calling(*args: Any) -> None:
        try:
            loop.call_soon_threadsafe(call, *args)
        except RuntimeError:
            pass  # the loop has closed: nobody is listening

    return calling


class AsyncClient(Requests):
    """:class:`Client` for ``asyncio``: the same methods, as coroutines.

    Canceling a task that is walking or running a command gives the walk or
    command up::

        async with await AsyncClient.login(server, name, password) as bot:
            walk = asyncio.create_task(bot.go_to((10, 8, -4), limit=60))
            async for event in bot.events():
                if event.kind == "HealthChanged":
                    walk.cancel()
    """

    def __init__(self, worker: Any) -> None:
        self._worker = worker
        self._loop: "asyncio.AbstractEventLoop | None" = None
        self._arrived = asyncio.Event()

    @classmethod
    async def login(
        cls,
        server: str,
        name: str,
        password: str,
        *,
        reconnect: "dict[str, Any] | None" = None,
        memory: "dict[str, Any] | None" = None,
        media_cache: "str | os.PathLike[str] | None" = None,
        forgotten_block_contents: bool = False,
        **config: Any,
    ) -> "AsyncClient":
        """As :meth:`Client.login`."""
        login = login_json(
            server,
            name,
            password,
            reconnect,
            memory,
            media_cache,
            forgotten_block_contents,
            config,
        )
        try:
            worker = await asyncio.to_thread(_native.Worker.login, login)
        except _native.NativeError as failed:
            raise Error.from_failure(str(failed)) from None
        return cls(worker)

    async def _ask(
        self, request: Any, convert: "Callable[[Any], Any]" = _same
    ) -> Any:
        loop = asyncio.get_running_loop()
        answered: "asyncio.Future[Any]" = loop.create_future()
        try:
            id = self._worker.send(
                json.dumps(request),
                _from_thread(loop, lambda ok, text: _settle(answered, ok, text)),
            )
        except _native.NativeError as failed:
            raise Error.from_failure(str(failed)) from None
        try:
            ok, text = await answered
        except asyncio.CancelledError:
            cancel = json.dumps({"Cancel": {"id": id}})
            self._worker.send(cancel, lambda ok, text: None)
            raise
        return convert(answer_of(ok, text))

    async def request(self, request: Any) -> Any:
        """As :meth:`Client.request`."""
        return await self._ask(request)

    def start(self, request: Any) -> int:
        """As :meth:`Client.start`. It returns at once, so it is not awaited."""
        id: int = self._worker.start(json.dumps(request))
        return id

    @overload
    async def next_event(self, timeout: None = None) -> Event: ...

    @overload
    async def next_event(self, timeout: float) -> "Event | None": ...

    async def next_event(self, timeout: "float | None" = None) -> "Event | None":
        """As :meth:`Client.next_event`. Safe to cancel."""
        loop = asyncio.get_running_loop()
        if self._loop is not loop:
            self._loop = loop
            self._arrived = asyncio.Event()
            self._worker.set_notify(_from_thread(loop, self._arrived.set))
        end = None if timeout is None else loop.time() + timeout
        while True:
            # cleared first, so that what arrives after looking is not missed
            self._arrived.clear()
            kind, text = self._worker.next_event(0)
            if kind == "event":
                return Event.from_json(json.loads(text))
            if kind == "ended":
                if text is None:
                    raise Closed("the connection has ended", "Closed")
                raise Error.from_failure(text)
            left = None if end is None else end - loop.time()
            if left is not None and left <= 0:
                return None
            try:
                await asyncio.wait_for(self._arrived.wait(), left)
            except TimeoutError:
                pass

    @overload
    def events(self, timeout: None = None) -> AsyncIterator[Event]: ...

    @overload
    def events(self, timeout: float) -> "AsyncIterator[Event | None]": ...

    async def events(
        self, timeout: "float | None" = None
    ) -> "AsyncIterator[Event | None]":
        """As :meth:`Client.events`."""
        while True:
            try:
                yield await self.next_event(timeout)
            except Closed:
                return

    def ignore_events(self, kinds: "list[str]") -> None:
        """As :meth:`Client.ignore_events`."""
        self._worker.ignore_events(kinds)

    @property
    def dropped_events(self) -> int:
        """How many events were dropped because too many were waiting."""
        dropped: int = self._worker.dropped_events()
        return dropped

    @property
    def closed(self) -> bool:
        """Whether the connection has ended."""
        closed: bool = self._worker.closed()
        return closed

    async def close(self) -> int:
        """As :meth:`Client.close`."""
        return await asyncio.to_thread(self._worker.close)

    async def __aenter__(self) -> "AsyncClient":
        return self

    async def __aexit__(self, *_: object) -> None:
        await self.close()
