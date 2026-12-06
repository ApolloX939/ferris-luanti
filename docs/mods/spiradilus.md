+++
kind = "mod"
id = "spiradilus"
name = "Spiradilus"
source = "https://github.com/ElCeejo/spiradilus"
commit = "b9f91aa"
tested = false

[entities]
hostile = [
    "spiradilus:spiradilus",
]
neutral = []
passive = []
dangerous = []
+++

# Spiradilus

Adds a ghostly crocodilian mini-boss. It needs [creatura](creatura.md).

## Entities

Its attack behavior (`spiradilus:attack` in `init.lua`) picks any nearby player while it is awake, with a bite, a tail swipe and a dodging attack.

What the list does not show:

- Only one exists in a world at a time: a second one removes itself when it loads.
- It does not attack while asleep.
