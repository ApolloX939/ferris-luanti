"""What can go wrong."""

from __future__ import annotations

import json
from typing import Any


class Error(Exception):
    """A request or the connection failed.

    ``error`` is what to match on, as the library names it: ``"Closed"``,
    ``{"Invalid": "..."}``, ``{"Client": {"Action": {"NoItem": "..."}}}``.
    """

    def __init__(self, message: str, error: Any = None) -> None:
        super().__init__(message)
        self.error = error

    @staticmethod
    def from_failure(failure: "dict[str, Any] | str") -> "Error":
        """The error for a failure from the native side, as JSON or read."""
        read: dict[str, Any] = (
            json.loads(failure) if isinstance(failure, str) else failure
        )
        error = read["error"]
        kind: type[Error] = Error
        if error == "Canceled":
            kind = Canceled
        elif error == "Closed":
            kind = Closed
        elif isinstance(error, dict):
            client = error.get("Client")
            if isinstance(client, dict) and "Denied" in client:
                kind = Denied
        return kind(read["message"], error)


class Denied(Error):
    """The server refused the login."""


class Closed(Error):
    """The client has left, or the connection has ended."""


class Canceled(Error):
    """The request was given up, by the program or by one that replaced it."""
