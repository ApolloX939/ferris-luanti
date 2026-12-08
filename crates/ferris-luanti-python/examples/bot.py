"""A bot that answers in chat.

    python bot.py [server] [name]

Say "!ping", "!pos" or "!come" to it; "!quit" sends it away. The password is
read from FERRIS_LUANTI_PASSWORD (empty if not set), and the name is
registered if it is free.
"""

import os
import re
import sys

import ferris_luanti

SAID = re.compile(r"<([^ <>]+)> (.*)", re.DOTALL)
# within what a server allows by default (8 messages per 10 seconds): the
# client's own default is higher, and the server refuses what goes over
CHAT = {"burst": 5, "per_second": 0.8}


def main() -> None:
    server = sys.argv[1] if len(sys.argv) > 1 else "127.0.0.1:30000"
    name = sys.argv[2] if len(sys.argv) > 2 else "PyBot"
    password = os.environ.get("FERRIS_LUANTI_PASSWORD", "")

    with ferris_luanti.Client.login(server, name, password, chat=CHAT) as bot:
        bot.send_chat("hello: !ping !pos !come !quit")
        for event in bot.events():
            if event.kind != "Chat":
                continue
            # servers often send chat as a line "<name> text"
            said = SAID.match(event.message)
            speaker, text = said.groups() if said else (event.sender, event.message)
            if speaker == name:
                continue
            if text == "!ping":
                bot.send_chat("pong")
            elif text == "!pos":
                bot.send_chat(f"I am at {bot.position()}")
            elif text == "!come":
                come(bot, speaker)
            elif text == "!quit":
                bot.send_chat("bye")
                # chat is paced, and leaving drops what is still waiting
                while bot.status()["queued_chat"]:
                    bot.next_event(0.1)
                return


def come(bot: ferris_luanti.Client, speaker: str) -> None:
    player = bot.player_object(speaker)
    if player is None:
        bot.send_chat("I cannot see you")
        return
    x, y, z = (round(player["position"][axis]) for axis in "xyz")
    try:
        bot.go_to((x, y, z), limit=60)
    except ferris_luanti.Error as error:
        bot.send_chat(f"I cannot get there: {error}")


if __name__ == "__main__":
    try:
        main()
    except ferris_luanti.Denied as error:
        sys.exit(f"the server refused the login: {error}")
    except ferris_luanti.Error as error:
        sys.exit(str(error))
    except KeyboardInterrupt:
        pass
