+++
kind = "mod"
id = "skeleton"
name = "Skeleton"
source = "https://codeberg.org/AntumLuanti/mod-skeleton"
commit = "2d6f93c"
tested = false

[entities]
hostile = []
neutral = [
    "skeleton:skeleton",
]
passive = []
dangerous = []
+++

# Skeleton

A skeleton mob. It needs [mobs_redo](mobs_redo.md).

## Entities

Sorted by mobs_redo's rules, as [mobs_redo](mobs_redo.md) explains: what a mob's definition sets, followed through its own code where it has any.

What the lists do not show:

- **`skeleton:skeleton`** is meant to be hostile, but its definition passes 100 as mobs_redo's `attack_chance`, so it never looks for a target: it only fights back, hitting for 13.

Its nodes were not reviewed.
