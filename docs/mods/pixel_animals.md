+++
kind = "mod"
id = "pixel_animals"
name = "[Pixel]Animals"
source = "https://github.com/kuacgo/pixel_animals"
commit = "d7291ec"
tested = false

[entities]
hostile = [
    "pixel_animals:bear",
    "pixel_animals:crocodile",
    "pixel_animals:hedgehogs",
    "pixel_animals:hyenas",
    "pixel_animals:leafcutter_ant",
    "pixel_animals:moose",
    "pixel_animals:ostrich",
    "pixel_animals:rattlesnake",
    "pixel_animals:shark",
    "pixel_animals:skunk",
    "pixel_animals:tiger",
]
neutral = [
    "pixel_animals:crow",
    "pixel_animals:elephant",
    "pixel_animals:frog",
    "pixel_animals:raccoon",
    "pixel_animals:seagull",
    "pixel_animals:vulture",
]
passive = [
    "pixel_animals:bat",
    "pixel_animals:capybara",
    "pixel_animals:catfish",
    "pixel_animals:hummingbird",
    "pixel_animals:jellyfish",
    "pixel_animals:marmot",
    "pixel_animals:seals",
    "pixel_animals:snail",
    "pixel_animals:squirrels",
    "pixel_animals:turkey",
]
dangerous = []
+++

# [Pixel]Animals

Add more animals to your world!. It needs [mobs_redo](mobs_redo.md).

## Entities

Sorted by mobs_redo's rules, as [mobs_redo](mobs_redo.md) explains: what a mob's definition sets, followed through its own code where it has any.

What the lists do not show:

- `pixel_animals:crow` attacks only `mobs_animal:rat`, and players only when hit.
- **`pixel_animals:frog`** attacks only bees.
- `pixel_animals:raccoon` attacks a player unprovoked only rarely: it looks for a target in 2% of seconds (`attack_chance` 98).
- `pixel_animals:seagull` attacks only `pixel_animals:catfish`, and players only when hit.
- `pixel_animals:vulture` attacks only `mobs_animal:rat`, and players only when hit.

Its nodes were not reviewed.
