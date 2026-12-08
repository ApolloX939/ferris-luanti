"""Writes ``_aio.pyi``: the asyncio client's types, every request a coroutine.

    python stubs.py            writes it
    python stubs.py --check    fails if it is out of date
"""

import ast
import sys
from pathlib import Path

PACKAGE = Path(__file__).parent / "python" / "ferris_luanti"

HEADER = """\
# Written by stubs.py: change _aio.py or _requests.py, then run it.

import os
from typing import Any, AsyncIterator, Sequence, overload

from ._events import Event
from ._requests import Position

"""


def _is_overload(node: "ast.FunctionDef | ast.AsyncFunctionDef") -> bool:
    return any(
        isinstance(d, ast.Name) and d.id == "overload" for d in node.decorator_list
    )


def methods(module: str, name: str) -> "list[ast.stmt]":
    tree = ast.parse((PACKAGE / module).read_text(encoding="utf-8"))
    (found,) = (n for n in tree.body if isinstance(n, ast.ClassDef) and n.name == name)
    kinds = (ast.FunctionDef, ast.AsyncFunctionDef)
    public = [
        node
        for node in found.body
        if isinstance(node, kinds)
        and (not node.name.startswith("_") or node.name.startswith("__"))
    ]
    overloaded = {node.name for node in public if _is_overload(node)}
    # of an overloaded method, only the overloads are declared
    public = [
        node for node in public if node.name not in overloaded or _is_overload(node)
    ]
    for node in public:
        node.body = [ast.Expr(ast.Constant(...))]
    return public


def stub() -> str:
    own = methods("_aio.py", "AsyncClient")
    # an async generator is declared as what calling it gives
    own = [
        ast.FunctionDef(**dict(ast.iter_fields(node)))
        if node.name == "events"
        else node
        for node in own
    ]
    asked = [
        ast.AsyncFunctionDef(**dict(ast.iter_fields(node)))
        for node in methods("_requests.py", "Requests")
    ]
    client = ast.ClassDef(
        name="AsyncClient",
        # not `Requests`: there the same names give values, not coroutines
        bases=[],
        keywords=[],
        body=own + asked,
        decorator_list=[],
        type_params=[],
    )
    text = ast.unparse(ast.fix_missing_locations(client))
    return HEADER + text + "\n"


def main() -> None:
    path = PACKAGE / "_aio.pyi"
    if "--check" in sys.argv:
        if not path.exists() or path.read_text(encoding="utf-8") != stub():
            sys.exit(f"{path.name} is out of date: run stubs.py")
    else:
        path.write_text(stub(), encoding="utf-8", newline="\n")


if __name__ == "__main__":
    main()
