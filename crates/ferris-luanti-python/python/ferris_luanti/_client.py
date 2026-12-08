"""The blocking client."""

from __future__ import annotations

import json
import os
from typing import Any, Callable, Iterator, overload

from . import _native
from ._errors import Closed, Error
from ._events import Event
from ._requests import Requests, _same


def login_json(
    server: str,
    name: str,
    password: str,
    reconnect: "dict[str, Any] | None",
    memory: "dict[str, Any] | None",
    media_cache: "str | os.PathLike[str] | None",
    forgotten_block_contents: bool,
    config: "dict[str, Any]",
) -> str:
    login: dict[str, Any] = {
        "server": server,
        "password": password,
        "config": {"player_name": name, **config},
        "reconnect": reconnect,
        "memory": memory,
        "media_cache": None if media_cache is None else os.fspath(media_cache),
        "forgotten_block_contents": forgotten_block_contents,
    }
    return json.dumps(login)


def answer_of(ok: bool, text: str) -> Any:
    """What a request came to: its answer, or the error raised."""
    if not ok:
        raise Error.from_failure(text)
    return json.loads(text)


class Client(Requests):
    """A client joined to a server, on a thread of its own.

    Make one with :meth:`login`, and leave with :meth:`close` or a ``with``
    block.
    """

    def __init__(self, worker: Any) -> None:
        self._worker = worker

    @classmethod
    def login(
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
    ) -> "Client":
        """Joins ``server`` (``"host:port"``), registering the name if it is
        free, and returns once the join is complete.

        ``reconnect`` says whether and how to come back when the connection
        is lost (``{}`` for the defaults). ``memory`` keeps what the client
        sees: ``{"url": "sqlite:bot.db", "name": "my server"}``.
        ``media_cache`` is a folder for the server's media files. Anything
        else is a setting of the session, such as ``view_range=2`` or
        ``media="None"``; a name that is not one is refused.
        """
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
            return cls(_native.Worker.login(login))
        except _native.NativeError as failed:
            raise Error.from_failure(str(failed)) from None

    def request(self, request: Any) -> Any:
        """Asks for something in the raw form, such as ``"Players"`` or
        ``{"SendChat": {"text": "hi"}}``, and waits for the answer."""
        return answer_of(*self._worker.request(json.dumps(request)))

    def _ask(self, request: Any, convert: "Callable[[Any], Any]" = _same) -> Any:
        return convert(self.request(request))

    def start(self, request: Any) -> int:
        """Asks without waiting. The answer comes as a ``"RequestDone"``
        event with the ``id`` given here, and ``result`` or ``error``."""
        id: int = self._worker.start(json.dumps(request))
        return id

    # with no timeout there is always an event to give
    @overload
    def next_event(self, timeout: None = None) -> Event: ...

    @overload
    def next_event(self, timeout: float) -> "Event | None": ...

    def next_event(self, timeout: "float | None" = None) -> "Event | None":
        """The next thing that happened, or ``None`` if ``timeout`` seconds
        pass first. Raises once no more will come: :class:`Closed`, or why
        the connection failed."""
        kind, text = self._worker.next_event(timeout)
        if kind == "event":
            return Event.from_json(json.loads(text))
        if kind == "timeout":
            return None
        if text is None:
            raise Closed("the connection has ended", "Closed")
        raise Error.from_failure(text)

    @overload
    def events(self, timeout: None = None) -> Iterator[Event]: ...

    @overload
    def events(self, timeout: float) -> "Iterator[Event | None]": ...

    def events(self, timeout: "float | None" = None) -> "Iterator[Event | None]":
        """The events as they come, until the connection ends. With a
        ``timeout``, ``None`` is given each time that long passes without
        one. A connection that failed raises."""
        while True:
            try:
                yield self.next_event(timeout)
            except Closed:
                return

    def ignore_events(self, kinds: "list[str]") -> None:
        """Leaves out events of these kinds, such as ``"ObjectMoved"``."""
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

    def close(self) -> int:
        """Leaves the server, and saves long-term memory.

        It leaves at once. Says how many chat messages and commands were still
        waiting for the chat allowance, and so were never sent. To have them
        sent, wait until ``status()["queued_chat"]`` is 0 before closing."""
        unsent: int = self._worker.close()
        return unsent

    def __enter__(self) -> "Client":
        return self

    def __exit__(self, *_: object) -> None:
        self.close()
