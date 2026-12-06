+++
kind = "mod"
id = "nssm"
name = "Not So Simple Mobs"
source = "https://codeberg.org/tenplus1/nssm"
commit = "d385ff2"
tested = false

[entities]
hostile = [
    "nssm:ant_queen",
    "nssm:ant_soldier",
    "nssm:black_widow",
    "nssm:bloco",
    "nssm:crab",
    "nssm:crocodile",
    "nssm:daddy_long_legs",
    "nssm:dolidrosaurus",
    "nssm:duck",
    "nssm:duckking",
    "nssm:echidna",
    "nssm:enderduck",
    "nssm:felucco",
    "nssm:flying_duck",
    "nssm:giant_sandworm",
    "nssm:icelamander",
    "nssm:icesnake",
    "nssm:kraken",
    "nssm:larva",
    "nssm:lava_titan",
    "nssm:manticore",
    "nssm:mantis",
    "nssm:mantis_beast",
    "nssm:masticone",
    "nssm:mese_dragon",
    "nssm:moonheron",
    "nssm:morbat1",
    "nssm:morbat2",
    "nssm:morbat3",
    "nssm:mordain",
    "nssm:morde",
    "nssm:morgre",
    "nssm:morgut",
    "nssm:morlu",
    "nssm:morvalar",
    "nssm:morvalar0",
    "nssm:morvalar1",
    "nssm:morvalar2",
    "nssm:morvalar3",
    "nssm:morvalar4",
    "nssm:morvalar5",
    "nssm:morvalar6",
    "nssm:morvy",
    "nssm:morwa",
    "nssm:night_master",
    "nssm:night_master_1",
    "nssm:night_master_2",
    "nssm:octopus",
    "nssm:phoenix",
    "nssm:pumpboom_large",
    "nssm:pumpboom_medium",
    "nssm:pumpboom_small",
    "nssm:pumpking",
    "nssm:sand_bloco",
    "nssm:sandworm",
    "nssm:scrausics",
    "nssm:signosigno",
    "nssm:snow_biter",
    "nssm:spiderduck",
    "nssm:stone_eater",
    "nssm:swimming_duck",
    "nssm:tarantula",
    "nssm:tarantula_propower",
    "nssm:uloboros",
    "nssm:werewolf",
    "nssm:white_werewolf",
    "nssm:xgaloctopus",
]
neutral = []
passive = [
    "nssm:ant_worker",
]
dangerous = [
    "nssm:duck_father",
    "nssm:morarrow",
    "nssm:roar_of_the_dragon",
    "nssm:snow_arrow",
    "nssm:spine",
    "nssm:super_gas",
    "nssm:thickwebball",
    "nssm:webball",
]
+++

# Not So Simple Mobs

Adds a host of creatures into your world with new weapons too. It needs [mobs_redo](mobs_redo.md).

## Entities

Sorted by mobs_redo's rules, as [mobs_redo](mobs_redo.md) explains: what a mob's definition sets, followed through its own code where it has any.

What the lists do not show:

- Many of its mobs dig or explode through nodes, and some spread blocks that hurt; see the mod for those.
- The **dangerous** entities are projectiles, shot by its mobs or thrown by players, that hurt a player they hit.
- Projectiles that do not hurt a player they hit are left out: `nssm:lava_arrow`, `nssm:phoenix_arrow`.

Its nodes were not reviewed.
