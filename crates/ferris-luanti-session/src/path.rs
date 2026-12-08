//! Finding a way to walk from one place to another, and following it.
//!
//! [`find_path`] searches the nodes of the map (A*) for a chain of places
//! the player can stand on, using the same collision boxes as [`physics`](crate::physics),
//! and [`PathFollower`] turns such a chain into [`WalkInput`]s one step at a
//! time. The search is a coarse one, on whole nodes: a place is a node where
//! the player's feet are, with room for its body above and something solid
//! (or a ladder) below. It knows these moves:
//!
//! - one node sideways, also diagonally if both nodes beside are free;
//! - up one node (a jump), and down a few (a drop, see
//!   [`PathOptions::max_drop`]);
//! - up and down a climbable node (a ladder).
//!
//! It does not swim (liquid nodes are avoided unless
//! [`PathOptions::avoid_liquid`] is off, and then are only walked through),
//! does not dig or place nodes, and treats every node with any collision box,
//! a slab included, as solid, so it goes over a slab by jumping. It looks at
//! the map as it is loaded: blocks that are not loaded are walls.
//!
//! It keeps out of nodes that hurt (see [`Hazard`]) unless
//! [`PathOptions::avoid_hazards`] is off: damaging ones anywhere in the body,
//! drowning ones at head height. With no safe way there is no path, so a
//! player already deep in a hazard needs the option off to get out.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};

use ferris_luanti_proto::content::Aabb;
use ferris_luanti_proto::wire::{V3f, V3s16};

use crate::physics::{Hazard, Solids, WalkInput};

/// How the search may move and how long it may take.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(default, deny_unknown_fields))]
pub struct PathOptions {
    /// The most nodes the search looks at before it gives up with
    /// [`PathError::TooFar`].
    pub max_visited: usize,
    /// How many nodes down the player may drop, walking off an edge.
    pub max_drop: u8,
    /// How many nodes high the player's body is (it needs this many free
    /// above its feet). The default player is 1.77 nodes.
    pub body_height: u8,
    /// Whether to go diagonally.
    pub diagonals: bool,
    /// Whether to keep out of nodes the player swims in.
    pub avoid_liquid: bool,
    /// Whether to keep out of nodes that hurt.
    pub avoid_hazards: bool,
}

impl PathOptions {
    /// Sets [`max_visited`](Self::max_visited).
    pub fn with_max_visited(mut self, nodes: usize) -> Self {
        self.max_visited = nodes;
        self
    }

    /// Sets [`max_drop`](Self::max_drop).
    pub fn with_max_drop(mut self, nodes: u8) -> Self {
        self.max_drop = nodes;
        self
    }

    /// Sets [`body_height`](Self::body_height).
    pub fn with_body_height(mut self, nodes: u8) -> Self {
        self.body_height = nodes;
        self
    }

    /// Sets [`diagonals`](Self::diagonals).
    pub fn with_diagonals(mut self, on: bool) -> Self {
        self.diagonals = on;
        self
    }

    /// Sets [`avoid_hazards`](Self::avoid_hazards).
    pub fn with_avoid_hazards(mut self, on: bool) -> Self {
        self.avoid_hazards = on;
        self
    }

    /// Sets [`avoid_liquid`](Self::avoid_liquid).
    pub fn with_avoid_liquid(mut self, on: bool) -> Self {
        self.avoid_liquid = on;
        self
    }
}

impl Default for PathOptions {
    fn default() -> Self {
        Self {
            max_visited: 20_000,
            max_drop: 3,
            body_height: 2,
            diagonals: true,
            avoid_liquid: true,
            avoid_hazards: true,
        }
    }
}

/// Why no path was found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum PathError {
    /// The server has not told the player's position yet, so there is no
    /// start. (Only from the session's `find_path`.)
    NoPosition,
    /// The place to go to cannot be stood on (inside something, or nothing
    /// to stand on, or liquid).
    GoalNotStandable,
    /// Everything reachable was searched and the place is not among it.
    NoPath,
    /// [`PathOptions::max_visited`] was reached first.
    TooFar,
}

impl std::fmt::Display for PathError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::NoPosition => "the player's position is not known",
            Self::GoalNotStandable => "the goal cannot be stood on",
            Self::NoPath => "there is no way there",
            Self::TooFar => "the search gave up before finding a way",
        })
    }
}

impl std::error::Error for PathError {}

/// The node where the feet of a player at `position` are: a player standing
/// on the floor at height 0.5 is in the node above the floor.
pub fn feet_node(position: V3f) -> Option<V3s16> {
    // a little above the exact height, where the feet rest on a floor
    let c = |v: f32| {
        let n = (v + 0.5).floor();
        (n.is_finite() && n.abs() < f32::from(i16::MAX)).then_some(n as i16)
    };
    Some(V3s16 {
        x: c(position.x)?,
        y: c(position.y + 0.1)?,
        z: c(position.z)?,
    })
}

#[derive(Clone, Copy)]
struct Cell {
    /// Nothing solid in it.
    passable: bool,
    liquid: bool,
    climbable: bool,
    hazard: Hazard,
}

impl Cell {
    /// Whether the node hurts a body in it; `head` if the head is.
    fn hurts(self, head: bool) -> bool {
        self.hazard.damage_per_second > 0 || (head && self.hazard.drowning > 0)
    }
}

struct Grid<'a, W: Solids> {
    world: &'a mut W,
    cells: HashMap<V3s16, Cell>,
    boxes: Vec<Aabb>,
}

impl<W: Solids> Grid<'_, W> {
    fn cell(&mut self, p: V3s16) -> Cell {
        if let Some(c) = self.cells.get(&p) {
            return *c;
        }
        self.boxes.clear();
        self.world.boxes(p, &mut self.boxes);
        let medium = self.world.medium(p).unwrap_or_default();
        let c = Cell {
            passable: self.boxes.is_empty(),
            liquid: medium.liquid_move_physics,
            climbable: medium.climbable,
            hazard: medium.hazard,
        };
        self.cells.insert(p, c);
        c
    }

    /// Free at `p` and the nodes above it, up to the body's height.
    fn room(&mut self, p: V3s16, o: &PathOptions) -> bool {
        (0..i16::from(o.body_height)).all(|dy| {
            let Some(y) = p.y.checked_add(dy) else {
                return false;
            };
            let c = self.cell(V3s16 { y, ..p });
            let head = dy + 1 == i16::from(o.body_height);
            c.passable && !(o.avoid_liquid && c.liquid) && !(o.avoid_hazards && c.hurts(head))
        })
    }

    fn standable(&mut self, p: V3s16, o: &PathOptions) -> bool {
        if !self.room(p, o) {
            return false;
        }
        if self.cell(p).climbable {
            return true;
        }
        let Some(y) = p.y.checked_sub(1) else {
            return false;
        };
        !self.cell(V3s16 { y, ..p }).passable
    }
}

fn add(p: V3s16, dx: i16, dy: i16, dz: i16) -> Option<V3s16> {
    Some(V3s16 {
        x: p.x.checked_add(dx)?,
        y: p.y.checked_add(dy)?,
        z: p.z.checked_add(dz)?,
    })
}

/// Costs are kept in hundredths so the queue can order them.
fn octile(a: V3s16, b: V3s16) -> u32 {
    let dx = u32::from(a.x.abs_diff(b.x));
    let dz = u32::from(a.z.abs_diff(b.z));
    let dy = u32::from(a.y.abs_diff(b.y));
    let (lo, hi) = (dx.min(dz), dx.max(dz));
    // the diagonal part costs 1.414 each and the rest 1, and height is
    // never cheaper than 0.3 a node
    141 * lo + 100 * (hi - lo) + 30 * dy
}

/// Finds a way from the node `from` (where the feet are) to `to`, as the
/// nodes to stand on in turn, `from` first. See the [module](self) for what
/// it can do. `world` is the same kind of thing [`physics::step`] walks in.
///
/// [`physics::step`]: crate::physics::step
pub fn find_path(
    world: &mut impl Solids,
    from: V3s16,
    to: V3s16,
    options: &PathOptions,
) -> Result<Vec<V3s16>, PathError> {
    let mut grid = Grid {
        world,
        cells: HashMap::new(),
        boxes: Vec::new(),
    };
    if !grid.standable(to, options) {
        return Err(PathError::GoalNotStandable);
    }
    if from == to {
        return Ok(vec![from]);
    }
    let mut best: HashMap<V3s16, u32> = HashMap::from([(from, 0)]);
    let mut came: HashMap<V3s16, V3s16> = HashMap::new();
    let mut queue = BinaryHeap::new();
    queue.push(Reverse((octile(from, to), 0u32, from.x, from.y, from.z)));
    let mut visited = 0usize;
    while let Some(Reverse((_, cost, x, y, z))) = queue.pop() {
        let here = V3s16 { x, y, z };
        if cost > best.get(&here).copied().unwrap_or(u32::MAX) {
            continue;
        }
        if here == to {
            let mut path = vec![here];
            let mut at = here;
            while let Some(&before) = came.get(&at) {
                path.push(before);
                at = before;
            }
            path.reverse();
            return Ok(path);
        }
        visited += 1;
        if visited > options.max_visited {
            return Err(PathError::TooFar);
        }
        for (next, step) in moves(&mut grid, here, options) {
            let total = cost + step;
            if total < best.get(&next).copied().unwrap_or(u32::MAX) {
                best.insert(next, total);
                came.insert(next, here);
                queue.push(Reverse((
                    total + octile(next, to),
                    total,
                    next.x,
                    next.y,
                    next.z,
                )));
            }
        }
    }
    Err(PathError::NoPath)
}

/// Where one move can take the player from `here`, with what it costs.
fn moves<W: Solids>(grid: &mut Grid<'_, W>, here: V3s16, o: &PathOptions) -> Vec<(V3s16, u32)> {
    let mut out = Vec::new();
    let on_ladder = grid.cell(here).climbable;
    // up and down a ladder
    if on_ladder {
        for dy in [1i16, -1] {
            if let Some(p) = add(here, 0, dy, 0)
                && grid.standable(p, o)
            {
                out.push((p, 200));
            }
        }
    }
    const SIDES: [(i16, i16); 8] = [
        (1, 0),
        (-1, 0),
        (0, 1),
        (0, -1),
        (1, 1),
        (1, -1),
        (-1, 1),
        (-1, -1),
    ];
    for (dx, dz) in SIDES {
        let diagonal = dx != 0 && dz != 0;
        if diagonal && !o.diagonals {
            continue;
        }
        let flat = if diagonal { 141 } else { 100 };
        // a diagonal needs both nodes beside it free as well
        let beside_free = |grid: &mut Grid<'_, W>, dy: i16| {
            !diagonal
                || [(dx, 0), (0, dz)]
                    .into_iter()
                    .all(|(ax, az)| add(here, ax, dy, az).is_some_and(|p| grid.room(p, o)))
        };
        // level
        if let Some(p) = add(here, dx, 0, dz)
            && beside_free(grid, 0)
            && grid.standable(p, o)
        {
            out.push((p, flat));
            continue;
        }
        if diagonal {
            // up and down moves are only made straight
            continue;
        }
        // up one node: jump, with room for the head above where it starts
        // and above where it lands, which the head rises into on the way
        let height = i16::from(o.body_height);
        if let (Some(p), Some(head), Some(landing_head)) = (
            add(here, dx, 1, dz),
            add(here, 0, height, 0),
            add(here, dx, height + 1, dz),
        ) && [head, landing_head].into_iter().all(|h| {
            let c = grid.cell(h);
            c.passable && !(o.avoid_hazards && c.hurts(true))
        }) && grid.standable(p, o)
        {
            out.push((p, flat + 50));
            continue;
        }
        // down: step off and fall until there is something to stand on
        let Some(edge) = add(here, dx, 0, dz) else {
            continue;
        };
        if !grid.room(edge, o) {
            continue;
        }
        for drop in 1..=i16::from(o.max_drop) {
            let Some(p) = add(here, dx, -drop, dz) else {
                break;
            };
            if grid.standable(p, o) {
                out.push((p, flat + 30 * u32::try_from(drop).unwrap_or(0)));
                break;
            }
            // the way down has to stay free
            if !grid.room(p, o) {
                break;
            }
        }
    }
    out
}

/// What [`PathFollower::next_input`] wants done.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub enum Follow {
    /// Walk with this input for the next step.
    Walk(WalkInput),
    /// The last place was reached.
    Arrived,
    /// No progress for [`PathFollower::stuck_after`] seconds: the map may
    /// have changed or something is in the way. Search again.
    Stuck,
}

/// Walks a path made by [`find_path`], one [`WalkInput`] at a time.
#[derive(Debug, Clone)]
pub struct PathFollower {
    path: Vec<V3s16>,
    next: usize,
    idle: f32,
    best_distance: f32,
    /// How many seconds without getting closer to the next place make it
    /// [`Follow::Stuck`].
    pub stuck_after: f32,
}

impl PathFollower {
    /// Follows `path`, starting at its second place (the first is where the
    /// player starts).
    pub fn new(path: Vec<V3s16>) -> Self {
        Self {
            path,
            next: 1,
            idle: 0.0,
            best_distance: f32::INFINITY,
            stuck_after: 3.0,
        }
    }

    /// The places left, the one being walked to first.
    pub fn remaining(&self) -> &[V3s16] {
        self.path.get(self.next..).unwrap_or(&[])
    }

    /// What to do for a step of `dt` seconds with the player at `position`.
    pub fn next_input(&mut self, position: V3f, dt: f32) -> Follow {
        let Some(feet) = feet_node(position) else {
            return Follow::Stuck;
        };
        loop {
            let Some(&target) = self.path.get(self.next) else {
                return Follow::Arrived;
            };
            let previous = self.path.get(self.next.wrapping_sub(1)).copied();
            let dist = (f32::from(target.x) - position.x).hypot(f32::from(target.z) - position.z);
            // up needs the height first, down is there once it is that low
            let height_ok = match previous {
                Some(p) if target.y > p.y => feet.y >= target.y,
                Some(p) if target.y < p.y => feet.y <= target.y,
                _ => true,
            };
            if dist < 0.3 && height_ok {
                self.next += 1;
                self.idle = 0.0;
                self.best_distance = f32::INFINITY;
                continue;
            }
            // progress is getting nearer, or a change of height
            let progress = dist + f32::from(feet.y.abs_diff(target.y)) * 0.5;
            if progress < self.best_distance - 0.02 {
                self.best_distance = progress;
                self.idle = 0.0;
            } else {
                self.idle += dt.max(0.0);
                if self.idle > self.stuck_after {
                    return Follow::Stuck;
                }
            }
            let mut input = WalkInput::toward(
                position,
                V3f {
                    x: f32::from(target.x),
                    y: 0.0,
                    z: f32::from(target.z),
                },
            );
            // above the target: jump (this also climbs a ladder)
            input.jump = target.y > feet.y;
            // straight down onto the target (a ladder, from the place just above
            // it): sink. Not for a drop off an edge, where sneaking would keep
            // the player on the edge it is walking off.
            let straight_down = previous.is_some_and(|p| p.x == target.x && p.z == target.z);
            input.sneak = straight_down && target.y < feet.y && dist < 0.3;
            return Follow::Walk(input);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::physics::{self, Body, FULL_NODE, Hazard, Medium, Params};
    use std::collections::HashSet;

    /// A floor of full nodes at y <= 0 and whatever else a test adds.
    #[derive(Default)]
    struct World {
        solid: HashSet<V3s16>,
        ladder: HashSet<V3s16>,
        liquid: HashSet<V3s16>,
        /// Nodes that damage whoever is in them.
        hurting: HashSet<V3s16>,
        /// Nodes a head cannot breathe in.
        drowning: HashSet<V3s16>,
        /// Nodes of the floor that are missing.
        holes: HashSet<(i16, i16)>,
        /// Nothing is loaded further than this many nodes from the origin in x and z.
        limit: Option<(i16, i16)>,
    }

    fn p(x: i16, y: i16, z: i16) -> V3s16 {
        V3s16 { x, y, z }
    }

    impl Solids for World {
        fn boxes(&mut self, pos: V3s16, out: &mut Vec<Aabb>) {
            let outside = self
                .limit
                .is_some_and(|(x, z)| pos.x.abs() > x || pos.z.abs() > z);
            let floor = pos.y <= 0 && !self.holes.contains(&(pos.x, pos.z));
            if outside || floor || self.solid.contains(&pos) {
                out.push(FULL_NODE);
            }
        }

        fn medium(&mut self, pos: V3s16) -> Option<Medium> {
            Some(Medium {
                climbable: self.ladder.contains(&pos),
                liquid_move_physics: self.liquid.contains(&pos),
                hazard: Hazard {
                    damage_per_second: u32::from(self.hurting.contains(&pos)),
                    drowning: u8::from(self.drowning.contains(&pos)),
                },
                ..Medium::default()
            })
        }
    }

    fn wall_x(w: &mut World, x: i16, z: std::ops::RangeInclusive<i16>, height: i16) {
        for z in z {
            for y in 1..=height {
                w.solid.insert(p(x, y, z));
            }
        }
    }

    /// The path from `(0, 1, 0)` to `(4, 1, 0)`.
    fn across(w: &mut World, options: &PathOptions) -> Result<Vec<V3s16>, PathError> {
        find_path(w, p(0, 1, 0), p(4, 1, 0), options)
    }

    #[test]
    fn hurting_nodes_are_walked_around_at_feet_and_head() {
        for height in [1, 2] {
            let mut w = World::default();
            w.hurting.insert(p(2, height, 0));
            let safe = across(&mut w, &PathOptions::default()).unwrap();
            assert!(safe.iter().all(|n| (n.x, n.z) != (2, 0)), "{safe:?}");
            let straight = across(&mut w, &PathOptions::default().with_avoid_hazards(false));
            assert_eq!(straight.unwrap().len(), 5);
        }
    }

    #[test]
    fn drowning_matters_only_at_head_height() {
        let mut w = World::default();
        w.drowning.insert(p(2, 1, 0));
        assert_eq!(across(&mut w, &PathOptions::default()).unwrap().len(), 5);
        w.drowning.insert(p(2, 2, 0));
        let safe = across(&mut w, &PathOptions::default()).unwrap();
        assert!(safe.iter().all(|n| (n.x, n.z) != (2, 0)), "{safe:?}");
    }

    #[test]
    fn with_no_safe_way_there_is_no_path() {
        let mut w = World {
            limit: Some((6, 3)),
            ..World::default()
        };
        for z in -3..=3 {
            w.hurting.insert(p(2, 1, z));
        }
        assert_eq!(
            across(&mut w, &PathOptions::default()),
            Err(PathError::NoPath)
        );
        let goal = find_path(&mut w, p(0, 1, 0), p(2, 1, 0), &PathOptions::default());
        assert_eq!(goal, Err(PathError::GoalNotStandable));
        assert!(across(&mut w, &PathOptions::default().with_avoid_hazards(false)).is_ok());
    }

    #[test]
    fn a_hazard_is_what_a_definition_damages_or_drowns_with() {
        let lava = ferris_luanti_proto::content::ContentFeatures {
            damage_per_second: 8,
            drowning: 1,
            ..Default::default()
        };
        let hazard = Medium::of(&lava).hazard;
        assert_eq!((hazard.damage_per_second, hazard.drowning), (8, 1));
        assert!(hazard.is_dangerous());
        assert!(!Hazard::default().is_dangerous());
    }

    #[test]
    fn a_straight_line_goes_straight() {
        let mut w = World::default();
        let path = find_path(&mut w, p(0, 1, 0), p(5, 1, 0), &PathOptions::default()).unwrap();
        assert_eq!(path.len(), 6);
        assert_eq!((path[0], path[5]), (p(0, 1, 0), p(5, 1, 0)));
        // the same place is a path of one
        assert_eq!(
            find_path(&mut w, p(0, 1, 0), p(0, 1, 0), &PathOptions::default()).unwrap(),
            vec![p(0, 1, 0)]
        );
    }

    #[test]
    fn diagonals_are_shorter_and_can_be_turned_off() {
        let mut w = World::default();
        let to = p(4, 1, 4);
        let diag = find_path(&mut w, p(0, 1, 0), to, &PathOptions::default()).unwrap();
        assert_eq!(diag.len(), 5);
        let options = PathOptions {
            diagonals: false,
            ..PathOptions::default()
        };
        assert_eq!(
            find_path(&mut w, p(0, 1, 0), to, &options).unwrap().len(),
            9
        );
    }

    #[test]
    fn a_wall_is_gone_around_and_a_diagonal_does_not_cut_its_corner() {
        let mut w = World::default();
        wall_x(&mut w, 2, -2..=2, 3);
        let path = find_path(&mut w, p(0, 1, 0), p(4, 1, 0), &PathOptions::default()).unwrap();
        assert!(path.iter().all(|n| !w.solid.contains(n)));
        assert!(path.iter().any(|n| n.z.abs() >= 3), "{path:?}");
        // each step is one node or one diagonal, and a diagonal's two sides are free
        for pair in path.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            assert!(a.x.abs_diff(b.x) <= 1 && a.z.abs_diff(b.z) <= 1);
            if a.x != b.x && a.z != b.z {
                assert!(!w.solid.contains(&p(a.x, 1, b.z)));
                assert!(!w.solid.contains(&p(b.x, 1, a.z)));
            }
        }
    }

    #[test]
    fn one_node_up_is_a_jump_and_two_is_too_high() {
        let mut w = World::default();
        w.solid.insert(p(2, 1, 0));
        let path = find_path(&mut w, p(0, 1, 0), p(2, 2, 0), &PathOptions::default()).unwrap();
        assert_eq!(path.last(), Some(&p(2, 2, 0)));
        // a wall two nodes high across a corridor with no way round, the
        // far side being a ledge it cannot be jumped onto either
        let mut w = World {
            limit: Some((10, 1)),
            ..World::default()
        };
        for z in -1..=1 {
            w.solid.insert(p(2, 1, z));
            w.solid.insert(p(2, 2, z));
        }
        assert_eq!(
            find_path(&mut w, p(0, 1, 0), p(4, 1, 0), &PathOptions::default()),
            Err(PathError::NoPath)
        );
    }

    #[test]
    fn a_jump_needs_room_for_the_head() {
        let mut w = World::default();
        w.solid.insert(p(1, 1, 0));
        w.solid.insert(p(0, 3, 0));
        w.limit = Some((10, 0));
        // a corridor one wide: up onto the ledge needs the node above the start free
        let r = find_path(&mut w, p(0, 1, 0), p(1, 2, 0), &PathOptions::default());
        assert_eq!(r, Err(PathError::NoPath));
    }

    #[test]
    fn a_jump_needs_room_for_the_head_where_it_lands() {
        let mut w = World::default();
        // a ledge one high with something hanging one node over it
        w.solid.insert(p(1, 1, 0));
        w.solid.insert(p(1, 4, 0));
        w.limit = Some((10, 0));
        let r = find_path(&mut w, p(0, 1, 0), p(2, 1, 0), &PathOptions::default());
        assert_eq!(r, Err(PathError::NoPath));
    }

    #[test]
    fn a_drop_is_made_up_to_the_limit() {
        let mut w = World::default();
        // a platform at y = 3 (so standing at 4) over the floor, with the goal below it
        for x in -2..=0 {
            for z in -1..=1 {
                w.solid.insert(p(x, 3, z));
            }
        }
        let path = find_path(&mut w, p(0, 4, 0), p(1, 1, 0), &PathOptions::default()).unwrap();
        assert_eq!(path.last(), Some(&p(1, 1, 0)));
        let options = PathOptions {
            max_drop: 1,
            ..PathOptions::default()
        };
        // with a drop of one only, it has to find another way down or none
        let r = find_path(&mut w, p(0, 4, 0), p(1, 1, 0), &options);
        assert!(r.is_err() || r.unwrap().len() > path.len());
    }

    #[test]
    fn ladders_go_up_and_down() {
        let mut w = World::default();
        // a tower of three nodes with a ladder up its side
        for y in 1..=3 {
            w.solid.insert(p(2, y, 0));
            w.ladder.insert(p(1, y, 0));
        }
        let path = find_path(&mut w, p(0, 1, 0), p(2, 4, 0), &PathOptions::default()).unwrap();
        assert!(path.contains(&p(1, 3, 0)), "{path:?}");
        assert_eq!(path.last(), Some(&p(2, 4, 0)));
        let back = find_path(&mut w, p(2, 4, 0), p(0, 1, 0), &PathOptions::default()).unwrap();
        assert_eq!(back.last(), Some(&p(0, 1, 0)));
    }

    #[test]
    fn liquid_is_avoided_unless_allowed() {
        let mut w = World {
            limit: Some((10, 3)),
            ..World::default()
        };
        for y in 1..=2 {
            for z in -3..=3 {
                w.liquid.insert(p(2, y, z));
            }
        }
        assert_eq!(
            find_path(&mut w, p(0, 1, 0), p(3, 1, 0), &PathOptions::default()),
            Err(PathError::NoPath)
        );
        let options = PathOptions {
            avoid_liquid: false,
            ..PathOptions::default()
        };
        assert!(find_path(&mut w, p(0, 1, 0), p(3, 1, 0), &options).is_ok());
    }

    #[test]
    fn bad_goals_and_searches_that_are_too_long_are_reported() {
        let mut w = World::default();
        w.solid.insert(p(3, 1, 0));
        // inside a node, in the air, and unloaded
        for to in [p(3, 1, 0), p(3, 5, 0), p(3, 0, 0)] {
            assert_eq!(
                find_path(&mut w, p(0, 1, 0), to, &PathOptions::default()),
                Err(PathError::GoalNotStandable),
                "{to:?}"
            );
        }
        let options = PathOptions {
            max_visited: 10,
            ..PathOptions::default()
        };
        assert_eq!(
            find_path(&mut w, p(0, 1, 0), p(50, 1, 0), &options),
            Err(PathError::TooFar)
        );
    }

    #[test]
    fn feet_are_in_the_node_above_the_floor() {
        let at = |x, y, z| feet_node(V3f { x, y, z });
        assert_eq!(at(0.2, 0.5, -0.4), Some(p(0, 1, 0)));
        // a hair under, as a settled body can be
        assert_eq!(at(0.0, 0.4999, 0.0), Some(p(0, 1, 0)));
        assert_eq!(at(f32::NAN, 0.0, 0.0), None);
    }

    /// Walking a found path with the physics gets to the end.
    fn walk_it(w: &mut World, from: V3f, to: V3s16) -> (V3f, bool) {
        let start = feet_node(from).unwrap();
        let path = find_path(w, start, to, &PathOptions::default()).unwrap();
        let mut follower = PathFollower::new(path);
        let params = Params::default();
        let mut body = Body {
            position: from,
            on_ground: true,
            ..Body::default()
        };
        for _ in 0..1200 {
            match follower.next_input(body.position, 0.05) {
                Follow::Walk(input) => physics::step(&mut body, input, &params, 0.05, w),
                Follow::Arrived => return (body.position, true),
                Follow::Stuck => return (body.position, false),
            }
        }
        (body.position, false)
    }

    #[test]
    fn a_follower_walks_around_a_wall_and_up_a_ledge() {
        let mut w = World::default();
        wall_x(&mut w, 3, -3..=3, 3);
        // and a step up on the far side
        w.solid.insert(p(6, 1, 0));
        let (end, arrived) = walk_it(
            &mut w,
            V3f {
                x: 0.0,
                y: 0.5,
                z: 0.0,
            },
            p(7, 1, 0),
        );
        assert!(arrived, "{end:?}");
        assert!((end.x - 7.0).abs() < 0.5 && (end.z).abs() < 0.5, "{end:?}");
        let (end, arrived) = walk_it(
            &mut w,
            V3f {
                x: 0.0,
                y: 0.5,
                z: 0.0,
            },
            p(6, 2, 0),
        );
        assert!(arrived && end.y > 1.4, "{end:?} {arrived}");
    }

    #[test]
    fn a_follower_climbs_a_ladder() {
        let mut w = World::default();
        for y in 1..=3 {
            w.solid.insert(p(2, y, 0));
            w.ladder.insert(p(1, y, 0));
        }
        let (end, arrived) = walk_it(
            &mut w,
            V3f {
                x: 0.0,
                y: 0.5,
                z: 0.0,
            },
            p(2, 4, 0),
        );
        assert!(arrived && end.y > 3.4, "{end:?} {arrived}");
    }

    #[test]
    fn a_follower_sneaks_down_a_ladder_but_not_off_an_edge() {
        // the player stands with its feet in the node at the height given
        let walking = |path: Vec<V3s16>, x: f32, feet_node_y: f32| match PathFollower::new(path)
            .next_input(
                V3f {
                    x,
                    y: feet_node_y - 0.4,
                    z: 0.0,
                },
                0.1,
            ) {
            Follow::Walk(input) => input,
            other => panic!("{other:?}"),
        };
        // straight down a column: sneak (the feet are in the node y = 5)
        assert!(walking(vec![p(0, 5, 0), p(0, 4, 0)], 0.0, 5.0).sneak);
        // a drop to the next column, even when already over it: no, or the
        // player would be held on the edge it is walking off
        let drop = walking(vec![p(0, 5, 0), p(1, 4, 0)], 0.8, 5.0);
        assert!(!drop.sneak);
        assert!(drop.speed > 0.0);
        // and the way up is a jump
        assert!(walking(vec![p(0, 3, 0), p(0, 4, 0)], 0.0, 3.0).jump);
    }

    #[test]
    fn a_follower_that_cannot_move_says_it_is_stuck() {
        let path = vec![p(0, 1, 0), p(5, 1, 0)];
        let mut f = PathFollower::new(path);
        let here = V3f {
            x: 0.0,
            y: 0.5,
            z: 0.0,
        };
        let mut result = Follow::Arrived;
        for _ in 0..100 {
            result = f.next_input(here, 0.1);
            if result == Follow::Stuck {
                break;
            }
        }
        assert_eq!(result, Follow::Stuck);
        assert_eq!(f.remaining(), &[p(5, 1, 0)]);
        // an empty or finished path has arrived
        assert_eq!(
            PathFollower::new(vec![]).next_input(here, 0.1),
            Follow::Arrived
        );
    }
}
