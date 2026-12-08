"""A bot that walks about while it listens, with asyncio.

    python async_bot.py [server] [name]

"!stop" in chat ends the walking, and "!quit" sends it away. The password is
read from FERRIS_LUANTI_PASSWORD (empty if not set).
"""

import asyncio
import os
import re
import sys

import ferris_luanti

SAID = re.compile(r"<([^ <>]+)> (.*)", re.DOTALL)


async def wander(bot: ferris_luanti.AsyncClient) -> None:
    """Walks a square: a few steps one way, then a quarter turn."""
    heading = 0.0
    while True:
        for _ in range(20):
            try:
                await bot.walk(0.1, heading=heading, speed=0.5)
            except ferris_luanti.Closed:
                return
            except ferris_luanti.Error:
                pass  # not placed in the world yet
            await asyncio.sleep(0.1)
        heading = (heading + 90.0) % 360.0


async def main() -> None:
    server = sys.argv[1] if len(sys.argv) > 1 else "127.0.0.1:30000"
    name = sys.argv[2] if len(sys.argv) > 2 else "PyBot"
    password = os.environ.get("FERRIS_LUANTI_PASSWORD", "")

    async with await ferris_luanti.AsyncClient.login(server, name, password) as bot:
        await bot.send_chat("hello: !stop !quit")
        walking = asyncio.create_task(wander(bot))
        async for event in bot.events():
            if event.kind != "Chat":
                continue
            # servers often send chat as a line "<name> text"
            said = SAID.match(event.message)
            speaker, text = said.groups() if said else (event.sender, event.message)
            if speaker == name:
                continue
            if text == "!stop":
                walking.cancel()
            elif text == "!quit":
                break
        walking.cancel()


if __name__ == "__main__":
    try:
        asyncio.run(main())
    except ferris_luanti.Error as error:
        sys.exit(str(error))
    except KeyboardInterrupt:
        pass
