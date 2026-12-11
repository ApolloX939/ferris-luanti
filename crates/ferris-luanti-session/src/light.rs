//! Lighting the map anew where a node is changed. The server tells only of
//! the node, and leaves the light to the client (`update_lighting_nodes` in
//! Luanti's `voxelalgorithms.cpp`).

use std::collections::{HashMap, VecDeque};

use ferris_luanti_proto::content::{ContentFeatures, ParamType};
use ferris_luanti_proto::map::Node;
use ferris_luanti_proto::wire::V3s16;

use crate::world::{DIRECTIONS, World, offset};

/// The day light of a node the sun shines straight into.
const SUN: u8 = 15;

/// What lighting needs to know of a kind of node.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Kind {
    /// Whether `param1` holds its light.
    holds: bool,
    /// Whether light passes through it.
    passes: bool,
    /// Whether sunlight goes down through it undimmed.
    sunlit: bool,
    /// The light it gives out.
    source: u8,
}

impl Kind {
    pub(crate) fn of(features: &ContentFeatures) -> Self {
        Self {
            holds: features.param_type == ParamType::Light,
            passes: features.light_propagates,
            sunlit: features.sunlight_propagates,
            source: features.light_source,
        }
    }
}

/// The two lights a node holds, by day and by night.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Bank {
    Day,
    Night,
}

impl Bank {
    fn read(self, node: Node) -> u8 {
        match self {
            Self::Day => node.param1 & 0x0f,
            Self::Night => node.param1 >> 4,
        }
    }

    fn written(self, mut node: Node, light: u8) -> Node {
        node.param1 = match self {
            Self::Day => (node.param1 & 0xf0) | light,
            Self::Night => (node.param1 & 0x0f) | (light << 4),
        };
        node
    }
}

struct Map<'a, F> {
    world: &'a mut World,
    kinds: HashMap<u16, Kind>,
    kind: F,
}

impl<F: FnMut(u16) -> Kind> Map<'_, F> {
    /// The node at `at` and its kind, if its block is here.
    fn node(&mut self, at: V3s16) -> Option<(Node, Kind)> {
        let node = self.world.node(at)?;
        let kind = &mut self.kind;
        let known = self.kinds.entry(node.content);
        Some((node, *known.or_insert_with(|| kind(node.content))))
    }

    fn light(&mut self, at: V3s16, bank: Bank) -> u8 {
        match self.node(at) {
            Some((node, kind)) if kind.holds => bank.read(node),
            _ => 0,
        }
    }

    fn set(&mut self, at: V3s16, bank: Bank, light: u8) {
        if let Some((node, kind)) = self.node(at)
            && kind.holds
        {
            self.world.set_node(at, bank.written(node, light));
        }
    }

    /// Takes away the light that came from `at`, which had `had`, and gives
    /// the places the dark is to be lit from.
    fn darken(&mut self, at: V3s16, bank: Bank, had: u8) -> Vec<V3s16> {
        let mut from = Vec::new();
        let mut gone = VecDeque::from([(at, had)]);
        while let Some((at, had)) = gone.pop_front() {
            for direction in DIRECTIONS {
                let Some(next) = offset(at, direction) else {
                    continue;
                };
                let Some((_, kind)) = self.node(next) else {
                    continue;
                };
                let light = self.light(next, bank);
                if light == 0 {
                    continue;
                }
                // sunlight goes down without growing weaker
                let below = direction.y < 0 && had == SUN && light == SUN;
                if light < had || (bank == Bank::Day && below) {
                    self.set(next, bank, kind.source);
                    if kind.source > 0 {
                        from.push(next);
                    }
                    gone.push_back((next, light));
                } else {
                    from.push(next);
                }
            }
        }
        from
    }

    /// Lets light spread on from these places.
    fn spread(&mut self, bank: Bank, from: Vec<V3s16>) {
        let mut lit = VecDeque::from(from);
        while let Some(at) = lit.pop_front() {
            let light = self.light(at, bank);
            if light <= 1 {
                continue;
            }
            for direction in DIRECTIONS {
                let Some(next) = offset(at, direction) else {
                    continue;
                };
                let Some((_, kind)) = self.node(next) else {
                    continue;
                };
                if kind.holds && kind.passes && self.light(next, bank) < light - 1 {
                    self.set(next, bank, light - 1);
                    lit.push_back(next);
                }
            }
        }
    }

    /// Lights anew around `at`, where `old` was before the node now there.
    fn relight(&mut self, at: V3s16, old: Node, bank: Bank) {
        let Some((_, kind)) = self.node(at) else {
            return;
        };
        let old_kind = (self.kind)(old.content);
        let had = if old_kind.holds { bank.read(old) } else { 0 };
        self.set(at, bank, 0);
        let mut from = self.darken(at, bank, had);

        let up = offset(at, V3s16 { x: 0, y: 1, z: 0 });
        let sunlit = bank == Bank::Day
            && kind.sunlit
            && match up.filter(|&up| self.node(up).is_some()) {
                Some(up) => self.light(up, bank) == SUN,
                // with nothing known above, it is as it was
                None => had == SUN,
            };
        if sunlit {
            let mut next = Some(at);
            while let Some(here) = next
                && let Some((_, kind)) = self.node(here)
                && kind.holds
                && kind.sunlit
            {
                self.set(here, bank, SUN);
                from.push(here);
                next = offset(here, V3s16 { x: 0, y: -1, z: 0 });
            }
        } else {
            let mut light = kind.source;
            if kind.passes {
                for direction in DIRECTIONS {
                    if let Some(next) = offset(at, direction) {
                        light = light.max(self.light(next, bank).saturating_sub(1));
                    }
                }
            }
            self.set(at, bank, light);
        }
        from.push(at);
        self.spread(bank, from);
    }
}

/// Lights the map anew after the node at `at`, which was `old`, has been
/// changed. `kind` says what each content id is to light.
pub(crate) fn relight(world: &mut World, at: V3s16, old: Node, kind: impl FnMut(u16) -> Kind) {
    let mut map = Map {
        world,
        kinds: HashMap::new(),
        kind,
    };
    for bank in [Bank::Day, Bank::Night] {
        map.relight(at, old, bank);
    }
}

#[cfg(test)]
mod tests {
    use ferris_luanti_proto::map::MapBlock;

    use super::*;

    const AIR: u16 = 1;
    const STONE: u16 = 2;
    const TORCH: u16 = 3;

    fn kind(content: u16) -> Kind {
        let clear = Kind {
            holds: true,
            passes: true,
            sunlit: true,
            source: 0,
        };
        match content {
            AIR => clear,
            TORCH => Kind {
                source: 13,
                ..clear
            },
            _ => Kind::default(),
        }
    }

    fn at(x: i16, y: i16, z: i16) -> V3s16 {
        V3s16 { x, y, z }
    }

    fn node(content: u16, day: u8, night: u8) -> Node {
        let mut node = Node::new(content);
        node.param1 = day | (night << 4);
        node
    }

    /// A block of stone.
    fn stone() -> World {
        let mut world = World::new();
        world.insert_block(at(0, 0, 0), MapBlock::filled(Node::new(STONE)));
        world
    }

    fn change(world: &mut World, p: V3s16, content: u16) {
        let old = world.node(p).unwrap();
        world.set_node(p, Node::new(content));
        relight(world, p, old, kind);
    }

    fn lights(world: &World, p: V3s16) -> (u8, u8) {
        let node = world.node(p).unwrap();
        (node.param1 & 0x0f, node.param1 >> 4)
    }

    /// A shaft open to the sky down to `floor`.
    fn shaft(world: &mut World, floor: i16) {
        for y in floor..16 {
            world.set_node(at(5, y, 5), node(AIR, SUN, 0));
        }
    }

    #[test]
    fn the_sun_comes_down_into_what_is_dug_below_it() {
        let mut world = stone();
        shaft(&mut world, 8);
        // a hollow under the floor of the shaft
        world.set_node(at(5, 6, 5), node(AIR, 0, 0));
        change(&mut world, at(5, 7, 5), AIR);
        assert_eq!(lights(&world, at(5, 7, 5)), (SUN, 0));
        assert_eq!(lights(&world, at(5, 6, 5)), (SUN, 0));
    }

    #[test]
    fn a_dug_node_is_lit_from_what_is_beside_it() {
        let mut world = stone();
        world.set_node(at(5, 5, 5), node(TORCH, 13, 13));
        change(&mut world, at(6, 5, 5), AIR);
        change(&mut world, at(7, 5, 5), AIR);
        assert_eq!(lights(&world, at(6, 5, 5)), (12, 12));
        assert_eq!(lights(&world, at(7, 5, 5)), (11, 11));
    }

    #[test]
    fn a_torch_lights_what_is_around_it_until_it_is_taken_away() {
        let mut world = stone();
        for x in 5..9 {
            world.set_node(at(x, 5, 5), node(AIR, 0, 0));
        }
        change(&mut world, at(5, 5, 5), TORCH);
        assert_eq!(lights(&world, at(5, 5, 5)), (13, 13));
        assert_eq!(lights(&world, at(8, 5, 5)), (10, 10));
        change(&mut world, at(5, 5, 5), AIR);
        assert_eq!(lights(&world, at(5, 5, 5)), (0, 0));
        assert_eq!(lights(&world, at(8, 5, 5)), (0, 0));
    }

    #[test]
    fn a_node_put_in_the_sun_shades_what_is_below() {
        let mut world = stone();
        shaft(&mut world, 5);
        world.set_node(at(6, 5, 5), node(AIR, 0, 0));
        change(&mut world, at(5, 8, 5), STONE);
        // the sun still reaches down to it, and no farther
        assert_eq!(lights(&world, at(5, 9, 5)), (SUN, 0));
        assert_eq!(lights(&world, at(5, 7, 5)), (0, 0));
        assert_eq!(lights(&world, at(5, 5, 5)), (0, 0));
        assert_eq!(lights(&world, at(6, 5, 5)), (0, 0));
        // and comes back when it is dug again
        change(&mut world, at(5, 8, 5), AIR);
        assert_eq!(lights(&world, at(5, 5, 5)), (SUN, 0));
        assert_eq!(lights(&world, at(6, 5, 5)), (14, 0));
    }
}
