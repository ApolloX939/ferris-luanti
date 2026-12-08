"""What happened."""

from __future__ import annotations

from typing import Any


class Event:
    """Something the server told the client, or that the client found out.

    ``kind`` is its name, such as ``"Chat"`` or ``"HealthChanged"``. Its
    details are attributes (``event.message``), and ``event["message"]``,
    ``event.get("message")`` and ``event.fields`` work too. A detail that is
    not a set of named ones is ``event.value``.
    """

    __slots__ = ("kind", "fields")

    def __init__(self, kind: str, fields: "dict[str, Any]") -> None:
        self.kind = kind
        self.fields = fields

    @classmethod
    def from_json(cls, event: Any) -> "Event":
        """From ``"Ready"`` or ``{"Chat": {...}}``."""
        if isinstance(event, str):
            return cls(event, {})
        ((kind, details),) = event.items()
        if not isinstance(details, dict):
            details = {"value": details}
        return cls(kind, details)

    def __getattr__(self, name: str) -> Any:
        # only called for what is not a slot
        try:
            return self.__getattribute__("fields")[name]
        except KeyError:
            raise AttributeError(
                f"a {self.kind!r} event has no {name!r}"
                f" (it has {sorted(self.fields)})"
            ) from None

    def __getitem__(self, name: str) -> Any:
        return self.fields[name]

    def get(self, name: str, default: Any = None) -> Any:
        """A detail, or ``default`` if the event does not have it."""
        return self.fields.get(name, default)

    def __eq__(self, other: object) -> bool:
        if not isinstance(other, Event):
            return NotImplemented
        return (self.kind, self.fields) == (other.kind, other.fields)

    def __repr__(self) -> str:
        return f"Event({self.kind!r}, {self.fields!r})"
