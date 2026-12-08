"""A client for the Luanti protocol.

::

    import ferris_luanti

    with ferris_luanti.Client.login("localhost:30000", "bot", "password") as bot:
        for event in bot.events():
            if event.kind == "Chat":
                print(event.message)
"""

from ._aio import AsyncClient
from ._client import Client
from ._errors import Canceled, Closed, Denied, Error
from ._events import Event
from ._native import __version__

__all__ = [
    "AsyncClient",
    "Canceled",
    "Client",
    "Closed",
    "Denied",
    "Error",
    "Event",
    "__version__",
]
