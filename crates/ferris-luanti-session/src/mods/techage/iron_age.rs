//! TA1, the iron age: charcoal from a pile of wood under dirt, a coal burner
//! that heats a melting pot, and a hammer and a gravel sieve for ore.
//!
//! A charcoal pile is a 3×3×3 cube of wood with a lighter at the center of
//! its bottom, all in a 5×5×5 shell of dirt (98 dirt, 26 wood). Lit with
//! flint and steel, the lighter starts burning a second later; the pile must
//! be whole within 10 seconds of that, or it collapses into burning coal.
//! Whole, it smokes for 20 minutes, then its bottom layer of wood has turned
//! to charcoal and the rest of the wood is gone.
//!
//! A player builds it with a hole in one side down to the lighter, lights the
//! lighter through the hole and closes the hole quickly; [`charcoal_pile`]
//! plans it so.
//!
//! A coal burner is a cobble tower on a 3×3 base: a lighter at the center of
//! the bottom level with one hole beside it, and above it a column of
//! charcoal with a ring of 8 cobble around each node. Lit, it burns for 20
//! minutes, with flames above the column as many nodes high as there is
//! charcoal: that is its heat. A melting pot set in the flame two nodes above
//! the tower melts what its recipes need no more heat for. [`coal_burner`]
//! plans one with a staircase beside it, to reach the top.
//!
//! A hammer smashes stone to gravel where it is ([`HAMMERS`]); a gravel
//! sieve punched with gravel sieves it, now and then into ore, and drops
//! what it gets under itself, for the player to pick up.

use ferris_luanti_proto::nodemeta::NodeMetadata;
use ferris_luanti_proto::wire::V3s16;

use ferris_luanti_proto::formspec::{Element, Formspec};

use std::collections::HashSet;

use ferris_luanti_proto::formspec::{Form, Submission};
use ferris_luanti_proto::message::{InteractAction, PointedThing};

use super::super::{ModError, NODE_FORM, field, flatten, number, plain, read_in, stacks};
use super::{Slot, Techage};
use crate::client::ClientError;
use crate::client::build::Step;
use crate::command::ReplyTiming;
use crate::session::{AuthProvider, Session};

/// The lighter, before it is lit.
pub const LIGHTER: &str = "techage:lighter";

/// A lighter that is lit, under a charcoal pile.
pub const LIGHTER_BURN: &str = "techage:lighter_burn";

/// Charcoal, what a pile leaves.
pub const CHARCOAL: &str = "techage:charcoal";

/// What lights a lighter.
pub const FLINT_AND_STEEL: &str = "fire:flint_and_steel";

/// What a pile is covered with.
pub const DIRT: &str = "default:dirt";

/// What a coal burner is built of.
pub const COBBLE: &str = "default:cobble";

/// A coal burner's lighter once lit.
pub const COAL_LIGHTER_BURN: &str = "techage:coal_lighter_burn";

/// What a coal burner's lighter turns to when it has burned out.
pub const ASH: &str = "techage:ash";

/// The start of the names of the flames above a coal burner
/// (`techage:flame1` to `techage:flame7`).
pub const FLAME: &str = "techage:flame";

/// A melting pot that is not melting.
pub const MELTING_POT: &str = "techage:meltingpot";

/// A melting pot that is melting.
pub const MELTING_POT_ACTIVE: &str = "techage:meltingpot_active";

/// The tab header of a melting pot's form: 1 is its inventory, 2 its
/// guide to the recipes.
pub const POT_TABS: &str = "tab";

/// Techage's hammers, which smash stone to gravel where it is, weakest
/// first.
pub const HAMMERS: [&str; 6] = [
    "techage:hammer_stone",
    "techage:hammer_bronze",
    "techage:hammer_steel",
    "techage:hammer_mese",
    "techage:hammer_diamond",
    "techage:hammer_meridium",
];

/// The gravel sieve at rest, the one to punch. While it sieves it turns
/// through `techage:sieve0` to `techage:sieve2`.
pub const SIEVE: &str = "techage:sieve3";

/// A gravel sieve, as the client sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GravelSieve {
    /// Where it is.
    pub pos: V3s16,
    /// How far through a round it is, 0 to 3; 3 is at rest.
    pub stage: u8,
    /// The gravel waiting to be sieved.
    pub src: Slot,
}

impl GravelSieve {
    /// Whether it is at rest with nothing to sieve.
    pub fn is_idle(&self) -> bool {
        self.stage == 3 && self.src.is_none()
    }
}

/// The gravel sieve at `pos`, a node named `name` with `metadata`.
pub fn gravel_sieve(pos: V3s16, name: &str, metadata: &NodeMetadata) -> Option<GravelSieve> {
    let stage = name.strip_prefix("techage:sieve")?.parse().ok()?;
    (stage <= 3).then(|| GravelSieve {
        pos,
        stage,
        src: stacks(metadata, "src").into_iter().next().flatten(),
    })
}

/// Where a charcoal pile is in its burning, read at its lighter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum PileState {
    /// The lighter is not lit.
    Unlit,
    /// The lighter is lit; the pile is not yet found whole, which it must be
    /// within 10 seconds or it collapses. Techage looks every 20 seconds.
    Starting,
    /// The pile is whole and smoking.
    Smoking,
    /// The pile has burned: charcoal is where the lighter was.
    Charcoal,
}

/// The state of the pile whose lighter is (or was) at a node named `name`
/// with `metadata`, or `None` if it is no part of a pile there.
pub fn pile_state(name: &str, metadata: Option<&NodeMetadata>) -> Option<PileState> {
    match name {
        LIGHTER => Some(PileState::Unlit),
        LIGHTER_BURN if metadata.is_some_and(|m| number(m, "running") == 1) => {
            Some(PileState::Smoking)
        }
        LIGHTER_BURN => Some(PileState::Starting),
        CHARCOAL => Some(PileState::Charcoal),
        _ => None,
    }
}

/// A charcoal pile to build, in order: [`build`](Self::build) leaves a hole
/// in its -x side down to the lighter, through which it is lit, and
/// [`close`](Self::close) fills the hole.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PilePlan {
    /// Where the lighter goes.
    pub lighter: V3s16,
    /// Everything but the hole, a layer at a time from the bottom, each
    /// layer from its center out.
    pub build: Vec<Step>,
    /// The hole: the wood beside the lighter, then the dirt beside that.
    pub close: Vec<Step>,
}

impl PilePlan {
    /// The empty node beside the lighter that lighting it points from.
    pub fn hole(&self) -> V3s16 {
        V3s16 {
            x: self.lighter.x - 1,
            ..self.lighter
        }
    }
}

/// The plan of a charcoal pile with its lighter at `lighter`, of the wood
/// `wood` (any of `group:wood`, such as `default:wood`). It stands on what
/// is below `lighter.y - 1`.
pub fn charcoal_pile(lighter: V3s16, wood: &str) -> PilePlan {
    let at = |dx: i16, dy: i16, dz: i16| V3s16 {
        x: lighter.x + dx,
        y: lighter.y + dy,
        z: lighter.z + dz,
    };
    let hole = [at(-1, 0, 0), at(-2, 0, 0)];
    let mut build = Vec::with_capacity(123);
    for dy in -1..=3 {
        // from the center out, so each node has a placed neighbor
        let mut layer: Vec<(i16, i16)> = (-2..=2)
            .flat_map(|dx| (-2..=2).map(move |dz| (dx, dz)))
            .collect();
        layer.sort_by_key(|&(dx, dz)| (dx.abs().max(dz.abs()), dx.abs() + dz.abs()));
        for (dx, dz) in layer {
            let pos = at(dx, dy, dz);
            if hole.contains(&pos) {
                continue;
            }
            let inside = (0..=2).contains(&dy) && dx.abs() <= 1 && dz.abs() <= 1;
            let item = match (inside, (dx, dy, dz)) {
                (true, (0, 0, 0)) => LIGHTER,
                (true, _) => wood,
                (false, _) => DIRT,
            };
            build.push(Step::new(pos, item));
        }
    }
    PilePlan {
        lighter,
        build,
        close: vec![Step::new(hole[0], wood), Step::new(hole[1], DIRT)],
    }
}

/// Where a coal burner is in its burning, read at its lighter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum BurnerState {
    /// The lighter is not lit.
    Unlit,
    /// The lighter is burning (the tower may still not be right, and not
    /// burn).
    Burning,
    /// It has burned out, to ash.
    Ash,
}

/// The state of the coal burner whose lighter is (or was) at a node named
/// `name`, or `None` if it is no part of a burner. A charcoal pile's lit
/// lighter is not a burner's.
pub fn burner_state(name: &str) -> Option<BurnerState> {
    match name {
        LIGHTER => Some(BurnerState::Unlit),
        COAL_LIGHTER_BURN => Some(BurnerState::Burning),
        ASH => Some(BurnerState::Ash),
        _ => None,
    }
}

/// A coal burner to build, with the staircase that reaches its top.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BurnerPlan {
    /// Where the lighter goes.
    pub lighter: V3s16,
    /// How many nodes of charcoal the column has, which is the heat.
    pub height: u8,
    /// In order: the base, the lighter's level (leaving the hole on its -x
    /// side), a cobble staircase on the +z side whose top step is from
    /// where the melting pot is in reach, then the column a level at a time.
    pub build: Vec<Step>,
    /// Where the melting pot goes: two nodes above the tower, in the flame.
    pub pot: V3s16,
}

impl BurnerPlan {
    /// The hole beside the lighter, which must stay empty while it burns.
    pub fn hole(&self) -> V3s16 {
        V3s16 {
            x: self.lighter.x - 1,
            ..self.lighter
        }
    }
}

/// Every place of a 3×3 square around (0, 0), from the center out.
fn square() -> Vec<(i16, i16)> {
    let mut square: Vec<(i16, i16)> = (-1..=1)
        .flat_map(|dx| (-1..=1).map(move |dz| (dx, dz)))
        .collect();
    square.sort_by_key(|&(dx, dz)| dx.abs() + dz.abs());
    square
}

/// The plan of a coal burner with its lighter at `lighter` and `height`
/// nodes of charcoal (5 is enough to melt iron; techage recommends 7 to
/// 11). It stands on what is below `lighter.y - 1`.
pub fn coal_burner(lighter: V3s16, height: u8) -> BurnerPlan {
    let h = i16::from(height);
    let at = |dx: i16, dy: i16, dz: i16| V3s16 {
        x: lighter.x + dx,
        y: lighter.y + dy,
        z: lighter.z + dz,
    };
    let mut build = Vec::new();
    for (dx, dz) in square() {
        build.push(Step::new(at(dx, -1, dz), COBBLE));
    }
    for (dx, dz) in square() {
        match (dx, dz) {
            (0, 0) => build.push(Step::new(lighter, LIGHTER)),
            (-1, 0) => {}
            _ => build.push(Step::new(at(dx, 0, dz), COBBLE)),
        }
    }
    // step k (1 to h) is a column k high whose top is at lighter.y - 2 + k,
    // the highest nearest the tower; a layer at a time from the bottom
    for layer in 0..h {
        for k in (layer + 1..=h).rev() {
            build.push(Step::new(at(0, layer - 1, 3 + h - k), COBBLE));
        }
    }
    for dy in 1..=h {
        for (dx, dz) in square() {
            let item = if (dx, dz) == (0, 0) { CHARCOAL } else { COBBLE };
            build.push(Step::new(at(dx, dy, dz), item));
        }
    }
    BurnerPlan {
        lighter,
        height,
        build,
        pot: at(0, h + 2, 0),
    }
}

/// A melting pot, as the client sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MeltingPot {
    /// Where it is.
    pub pos: V3s16,
    /// Whether it is melting.
    pub active: bool,
    /// The heat it last said it has (0 without a fire under it).
    pub heat: u32,
    /// What it melts, 4 slots.
    pub src: Vec<Slot>,
    /// What it has made, 4 slots; nothing can be put there.
    pub dst: Vec<Slot>,
}

/// The melting pot at `pos`, a node named `name` with `metadata`.
pub fn melting_pot(pos: V3s16, name: &str, metadata: &NodeMetadata) -> Option<MeltingPot> {
    let active = match name {
        MELTING_POT => false,
        MELTING_POT_ACTIVE => true,
        _ => return None,
    };
    let infotext = plain(field(metadata, "infotext").unwrap_or_default());
    let heat = infotext
        .split_once("heat=")
        .and_then(|(_, rest)| {
            let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
            digits.parse().ok()
        })
        .unwrap_or(0);
    Some(MeltingPot {
        pos,
        active,
        heat,
        src: stacks(metadata, "src"),
        dst: stacks(metadata, "dst"),
    })
}

/// One of a melting pot's recipes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MeltingRecipe {
    /// What is melted, one of each (up to 4).
    pub inputs: Vec<String>,
    /// What it makes.
    pub output: String,
    /// How many.
    pub count: u16,
    /// The heat it needs at least.
    pub heat: u32,
    /// How many seconds it takes.
    pub time: u32,
}

/// A page of a melting pot's guide.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuidePage {
    /// Which recipe, counting from 1.
    pub index: u32,
    /// How many recipes there are.
    pub total: u32,
    /// The recipe.
    pub recipe: MeltingRecipe,
}

/// The guide page a melting pot's form shows, if it shows one.
pub fn guide_page(formspec: &str) -> Option<GuidePage> {
    guide_in(&Formspec::parse(formspec))
}

/// The guide page a parsed melting pot's form shows, if it shows one.
fn guide_in(spec: &Formspec) -> Option<GuidePage> {
    let mut elements = Vec::new();
    flatten(&spec.elements, &mut elements);
    let mut inputs = Vec::new();
    let mut output = None;
    let mut numbers = None;
    let mut index = None;
    for element in elements {
        match element {
            Element::ItemImageButton { item, name, .. } => match name.as_str() {
                "b1" | "b2" | "b3" | "b4" if !item.is_empty() => inputs.push(item.clone()),
                "b5" => output = Some(item.clone()),
                _ => {}
            },
            Element::Label { text, .. } => {
                let text = plain(text);
                if let Some(rest) = text.strip_prefix("Recipe ") {
                    let (i, n) = rest.split_once(" of ")?;
                    index = Some((i.trim().parse().ok()?, n.trim().parse().ok()?));
                } else if let Some((heat, time)) = text.split_once('/') {
                    let number = |t: &str| -> Option<u32> {
                        let digits: String = t
                            .chars()
                            .skip_while(|c| !c.is_ascii_digit())
                            .take_while(char::is_ascii_digit)
                            .collect();
                        digits.parse().ok()
                    };
                    numbers = Some((number(heat)?, number(time)?));
                }
            }
            _ => {}
        }
    }
    let output = output?;
    let (output, count) = match output.split_once(' ') {
        Some((name, count)) => (name.to_string(), count.trim().parse().ok()?),
        None => (output, 1),
    };
    let (heat, time) = numbers?;
    let (index, total) = index?;
    Some(GuidePage {
        index,
        total,
        recipe: MeltingRecipe {
            inputs,
            output,
            count,
            heat,
            time,
        },
    })
}

impl<A: AuthProvider> Techage<'_, A> {
    /// The charcoal pile whose lighter is (or was) at `pos`. `None` if the
    /// client sees no lighter or charcoal there.
    #[must_use]
    pub fn charcoal_pile(&self, pos: V3s16) -> Option<PileState> {
        let session = self.client.session();
        let name = session.node_name(session.world().node(pos)?.content)?;
        pile_state(name, session.world().metadata(pos))
    }

    /// Builds `plan` as a player does ([`Client::build`](crate::client::Client::build)), lights its
    /// lighter through the hole with flint and steel, and closes the hole,
    /// well within the 10 seconds a lit pile has to be whole. The player
    /// needs all of the plan's items and `fire:flint_and_steel`. Returns
    /// the pile's state, which is [`PileState::Starting`] until techage
    /// next looks (within 20 seconds), then [`PileState::Smoking`].
    pub async fn build_charcoal_pile(&mut self, plan: &PilePlan) -> Result<PileState, ClientError> {
        let hole: Vec<V3s16> = plan.close.iter().map(|s| s.at).collect();
        self.client.build(&plan.build, &hole).await?;
        self.light(plan.lighter, plan.hole()).await?;
        self.client.build(&plan.close, &[]).await?;
        self.charcoal_pile(plan.lighter)
            .ok_or_else(|| ModError::NoAnswer.into())
    }

    /// Lights the lighter at `pos` with flint and steel, pointing at it from
    /// the empty node `from`, as a player does, and waits for it to burn
    /// (a second later). The player walks within reach if it is not.
    pub async fn light(&mut self, pos: V3s16, from: V3s16) -> Result<(), ClientError> {
        self.client.wield_item(FLINT_AND_STEEL).await?;
        // and out of the way of the hole, and of what is beyond it
        let beyond = V3s16 {
            x: 2 * from.x - pos.x,
            y: 2 * from.y - pos.y,
            z: 2 * from.z - pos.z,
        };
        let keep_clear = HashSet::from([from, beyond]);
        self.client.come_within_reach(pos, &keep_clear).await?;
        self.client
            .use_item(PointedThing::Node {
                under: pos,
                above: from,
            })
            .await?;
        self.client
            .wait_until(ReplyTiming::default().limit, |s| {
                s.world()
                    .node(pos)
                    .and_then(|n| s.node_name(n.content))
                    .is_some_and(|n| n != LIGHTER)
            })
            .await
    }

    /// The coal burner whose lighter is (or was) at `pos`. `None` if the
    /// client sees no burner's lighter or ash there.
    #[must_use]
    pub fn coal_burner(&self, pos: V3s16) -> Option<BurnerState> {
        let session = self.client.session();
        burner_state(session.node_name(session.world().node(pos)?.content)?)
    }

    /// Builds `plan` as a player does ([`Client::build`](crate::client::Client::build)), staircase and
    /// all, and lights its lighter through the hole with flint and steel.
    /// The player needs all of the plan's items and `fire:flint_and_steel`,
    /// and ends within reach of the lighter. Returns the burner's state,
    /// [`BurnerState::Burning`].
    pub async fn build_coal_burner(
        &mut self,
        plan: &BurnerPlan,
    ) -> Result<BurnerState, ClientError> {
        let hole = plan.hole();
        let beyond = V3s16 {
            x: hole.x - 1,
            ..hole
        };
        self.client.build(&plan.build, &[hole, beyond]).await?;
        self.light(plan.lighter, hole).await?;
        self.coal_burner(plan.lighter)
            .ok_or_else(|| ModError::NoAnswer.into())
    }

    /// Sets a melting pot (from the player's inventory) into the flame of
    /// the burning burner of `plan`, as a player does: it waits for the
    /// flame to reach there, walks within reach (up the staircase) and
    /// places the pot into the flame. Returns the pot.
    pub async fn set_melting_pot(&mut self, plan: &BurnerPlan) -> Result<MeltingPot, ClientError> {
        let pot = plan.pot;
        let keep_clear = HashSet::from([plan.hole()]);
        self.client.wield_item(MELTING_POT).await?;
        self.client.come_within_reach(pot, &keep_clear).await?;
        // the burner takes its flames away and puts them back every cycle,
        // which the client sees as two changes
        self.client
            .wait_until(ReplyTiming::default().limit, |s| {
                s.world()
                    .node(pot)
                    .and_then(|n| s.node_name(n.content))
                    .is_some_and(|n| n.starts_with(FLAME))
            })
            .await?;
        self.client
            .place_step(&Step::new(pot, MELTING_POT), &keep_clear)
            .await?;
        self.client
            .wait_until(ReplyTiming::default().limit, |s| {
                read_in(s, pot, melting_pot).is_some()
            })
            .await?;
        self.known_pot(pot)
    }

    /// Smashes the stone (or cobble) at `pos` to gravel with a techage
    /// hammer from the player's inventory, as a player does: wields the
    /// first hammer of [`HAMMERS`] it has, walks within reach and digs it.
    /// The node turns to gravel where it is (and falls if nothing is under
    /// it); the player does not keep the stone. Returns what the node is
    /// then. [`BuildError::NoItem`](crate::client::build::BuildError::NoItem)
    /// without a hammer.
    pub async fn smash(&mut self, pos: V3s16) -> Result<String, ClientError> {
        let hammer = {
            let session = self.client.session();
            HAMMERS
                .into_iter()
                .find(|h| {
                    session
                        .inventory()
                        .list("main")
                        .is_some_and(|l| l.items.iter().any(|s| s.name == *h))
                })
                .unwrap_or(HAMMERS[0])
        };
        self.client.wield_item(hammer).await?;
        self.client.come_within_reach(pos, &HashSet::new()).await?;
        let name_at = |s: &Session<A>| {
            s.world()
                .node(pos)
                .and_then(|n| s.node_name(n.content))
                .map(str::to_string)
        };
        let before = name_at(self.client.session());
        let params = self.client.dig(pos).await?;
        let limit =
            std::time::Duration::from_secs_f32(params.time.max(0.0)) + ReplyTiming::default().limit;
        self.client
            .wait_until(limit, |s| name_at(s) != before)
            .await?;
        // the dig takes the node away, and the hammer puts gravel there a
        // moment later
        let gravel = |s: &Session<A>| name_at(s).is_some_and(|n| n.ends_with("gravel"));
        match self
            .client
            .wait_until(std::time::Duration::from_secs(1), gravel)
            .await
        {
            Ok(()) | Err(ClientError::Mod(ModError::NoAnswer)) => {}
            Err(e) => return Err(e),
        }
        let session = self.client.session();
        Ok(session
            .world()
            .node(pos)
            .and_then(|n| session.node_name(n.content))
            .unwrap_or_default()
            .to_string())
    }

    /// The gravel sieve at `pos`. `None` if the client has none there.
    #[must_use]
    pub fn gravel_sieve(&self, pos: V3s16) -> Option<GravelSieve> {
        read_in(self.client.session(), pos, gravel_sieve)
    }

    /// Sieves one of `gravel` (`default:gravel` or `techage:basalt_gravel`)
    /// with the gravel sieve at `pos`, as a player does: waits for it to be
    /// at rest, wields the gravel, walks within reach and punches the sieve,
    /// which takes one and starts. About 4.5 seconds later it drops what it
    /// sieved out under itself, which [`Client::pick_up`] takes. Returns the
    /// sieve as it starts.
    ///
    /// [`Client::pick_up`]: crate::client::Client::pick_up
    pub async fn sieve(&mut self, pos: V3s16, gravel: &str) -> Result<GravelSieve, ClientError> {
        let at_rest = |s: &Session<A>| read_in(s, pos, gravel_sieve).is_some_and(|g| g.stage == 3);
        self.client
            .wait_until(std::time::Duration::from_secs(10), at_rest)
            .await?;
        self.client.wield_item(gravel).await?;
        self.client.come_within_reach(pos, &HashSet::new()).await?;
        let above = V3s16 {
            y: pos.y + 1,
            ..pos
        };
        // a punch is the start of a dig
        self.client.start_digging(pos, above).await?;
        self.client
            .interact(InteractAction::StopDigging, PointedThing::Nothing)
            .await?;
        let started = |s: &Session<A>| read_in(s, pos, gravel_sieve).is_some_and(|g| g.stage != 3);
        self.client
            .wait_until(ReplyTiming::default().limit, started)
            .await?;
        self.gravel_sieve(pos)
            .ok_or_else(|| ModError::NoAnswer.into())
    }

    /// The melting pot at `pos`. `None` if the client has none there.
    #[must_use]
    pub fn melting_pot(&self, pos: V3s16) -> Option<MeltingPot> {
        read_in(self.client.session(), pos, melting_pot)
    }

    /// The melting pot at `pos`. [`ModError::NotAvailable`] if the client
    /// has none there.
    fn known_pot(&self, pos: V3s16) -> Result<MeltingPot, ClientError> {
        self.melting_pot(pos)
            .ok_or_else(|| ModError::NotAvailable.into())
    }

    /// Puts up to `count` items from slot `from` of the player's main list
    /// into the melting pot at `pos`, as [`put_in`](Self::put_in) does for a
    /// machine. With heat enough for its recipe, the pot starts melting.
    pub async fn put_in_pot(
        &mut self,
        pos: V3s16,
        from: u32,
        count: u16,
    ) -> Result<MeltingPot, ClientError> {
        self.known_pot(pos)?;
        self.move_in(pos, "src", from, count).await?;
        self.known_pot(pos)
    }

    /// Takes what the melting pot at `pos` has made, as
    /// [`take_out`](Self::take_out) does for a machine.
    pub async fn take_from_pot(&mut self, pos: V3s16) -> Result<MeltingPot, ClientError> {
        self.known_pot(pos)?;
        self.move_out(pos, "dst").await?;
        self.known_pot(pos)
    }

    /// Waits until the melting pot at `pos` is as `done` says, as the client
    /// sees it, at most `limit`.
    pub async fn wait_for_pot(
        &mut self,
        pos: V3s16,
        limit: std::time::Duration,
        done: impl Fn(&MeltingPot) -> bool,
    ) -> Result<MeltingPot, ClientError> {
        self.client
            .wait_until(limit, |s| {
                read_in(s, pos, melting_pot).is_some_and(|p| done(&p))
            })
            .await?;
        self.known_pot(pos)
    }

    /// Every recipe of the melting pot at `pos`, read from its guide as a
    /// player does: its guide tab, then a page at a time with `>>` from the
    /// first. The form is back on its inventory tab after. The pot must be
    /// in reach.
    pub async fn melting_recipes(&mut self, pos: V3s16) -> Result<Vec<MeltingRecipe>, ClientError> {
        self.known_pot(pos)?;
        let mut page = self.pot_form(pos, |f| f.select_tab(POT_TABS, 2)).await?;
        while page.index > 1 {
            let index = page.index;
            page = self.pot_form(pos, |f| f.press("priv")).await?;
            if page.index >= index {
                return Err(ModError::NoAnswer.into());
            }
        }
        let mut recipes = vec![page.recipe.clone()];
        while page.index < page.total {
            let index = page.index;
            page = self.pot_form(pos, |f| f.press("next")).await?;
            if page.index != index + 1 {
                return Err(ModError::NoAnswer.into());
            }
            recipes.push(page.recipe.clone());
        }
        self.pot_answer(pos, |f| f.select_tab(POT_TABS, 1)).await?;
        let shows_inventory = |s: &Session<A>| {
            s.node_formspec(pos)
                .is_some_and(|f| guide_in(f.formspec()).is_none())
        };
        self.client
            .wait_until(ReplyTiming::default().limit, shows_inventory)
            .await?;
        Ok(recipes)
    }

    /// Answers the form of the melting pot at `pos` as `answer` says.
    /// [`ModError::NotAvailable`] if there is no form, or not that input.
    async fn pot_answer(
        &mut self,
        pos: V3s16,
        answer: impl FnOnce(&mut Form) -> Option<Submission>,
    ) -> Result<(), ClientError> {
        let mut form = self
            .client
            .session()
            .node_formspec(pos)
            .ok_or(ModError::NotAvailable)?;
        let submission = answer(&mut form).ok_or(ModError::NotAvailable)?;
        self.client
            .send_node_fields(pos, NODE_FORM, &submission)
            .await
    }

    /// Answers the pot's form, then waits for the guide page that comes
    /// back: a new one, unless the answer could not change it.
    async fn pot_form(
        &mut self,
        pos: V3s16,
        answer: impl FnOnce(&mut Form) -> Option<Submission>,
    ) -> Result<GuidePage, ClientError> {
        let before = self.guide_shown(pos);
        self.pot_answer(pos, answer).await?;
        let changed = |s: &Session<A>| {
            let page = s.node_formspec(pos).and_then(|f| guide_in(f.formspec()));
            page.is_some() && page != before
        };
        // at the first or the last page, the answer changes nothing
        match self
            .client
            .wait_until(ReplyTiming::default().limit, changed)
            .await
        {
            Ok(()) => {}
            Err(ClientError::Mod(ModError::NoAnswer)) if before.is_some() => {}
            Err(e) => return Err(e),
        }
        self.guide_shown(pos)
            .ok_or_else(|| ModError::NoAnswer.into())
    }

    /// The guide page the pot at `pos` shows, if it shows one.
    fn guide_shown(&self, pos: V3s16) -> Option<GuidePage> {
        let form = self.client.session().node_formspec(pos)?;
        guide_in(form.formspec())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    const LIGHT: V3s16 = V3s16 { x: 10, y: 5, z: -4 };

    fn count(steps: &[Step], item: &str) -> usize {
        steps.iter().filter(|s| s.item == item).count()
    }

    #[test]
    fn a_charcoal_pile_is_planned_whole_with_its_hole_last() {
        let plan = charcoal_pile(LIGHT, "default:wood");
        let all: Vec<Step> = plan.build.iter().chain(&plan.close).cloned().collect();
        assert_eq!(all.len(), 125);
        assert_eq!(
            all.iter().map(|s| s.at).collect::<HashSet<_>>().len(),
            125,
            "each place once"
        );
        assert_eq!(count(&all, "default:wood"), 26);
        assert_eq!(count(&all, DIRT), 98);
        assert_eq!(count(&all, LIGHTER), 1);
        assert!(plan.build.contains(&Step::new(LIGHT, LIGHTER)));
        // the wood is the cube above the lighter's layer, around it
        for step in all.iter().filter(|s| s.item == "default:wood") {
            let (dx, dy, dz) = (
                step.at.x - LIGHT.x,
                step.at.y - LIGHT.y,
                step.at.z - LIGHT.z,
            );
            assert!(
                dx.abs() <= 1 && dz.abs() <= 1 && (0..=2).contains(&dy),
                "{step:?}"
            );
        }
        assert_eq!(plan.hole(), V3s16 { x: 9, ..LIGHT });
        assert_eq!(
            plan.close,
            vec![
                Step::new(V3s16 { x: 9, ..LIGHT }, "default:wood"),
                Step::new(V3s16 { x: 8, ..LIGHT }, DIRT),
            ]
        );
    }

    #[test]
    fn each_node_of_a_pile_has_a_neighbor_when_its_turn_comes() {
        let plan = charcoal_pile(LIGHT, "default:wood");
        let mut placed = HashSet::new();
        for step in plan.build.iter().chain(&plan.close) {
            let p = step.at;
            // the bottom layer stands on the ground
            let held = p.y == LIGHT.y - 1
                || [
                    V3s16 { y: p.y - 1, ..p },
                    V3s16 { x: p.x - 1, ..p },
                    V3s16 { x: p.x + 1, ..p },
                    V3s16 { z: p.z - 1, ..p },
                    V3s16 { z: p.z + 1, ..p },
                ]
                .iter()
                .any(|n| placed.contains(n));
            assert!(held, "{step:?}");
            placed.insert(p);
        }
    }

    #[test]
    fn a_pile_is_read_at_its_lighter() {
        let mut running = NodeMetadata::default();
        running.fields.insert("running".to_string(), b"1".to_vec());
        assert_eq!(pile_state(LIGHTER, None), Some(PileState::Unlit));
        assert_eq!(pile_state(LIGHTER_BURN, None), Some(PileState::Starting));
        assert_eq!(
            pile_state(LIGHTER_BURN, Some(&NodeMetadata::default())),
            Some(PileState::Starting)
        );
        assert_eq!(
            pile_state(LIGHTER_BURN, Some(&running)),
            Some(PileState::Smoking)
        );
        assert_eq!(pile_state(CHARCOAL, None), Some(PileState::Charcoal));
        assert_eq!(pile_state("default:dirt", None), None);
    }

    #[test]
    fn a_coal_burner_is_planned_with_its_hole_and_stairs() {
        let plan = coal_burner(LIGHT, 5);
        let steps = &plan.build;
        assert_eq!(
            steps.iter().map(|s| s.at).collect::<HashSet<_>>().len(),
            steps.len(),
            "each place once"
        );
        // base 9, lighter level 7, rings 8 a level, and stairs 1 + 2 + ... + 5
        assert_eq!(count(steps, COBBLE), 9 + 7 + 8 * 5 + 15);
        assert_eq!(count(steps, CHARCOAL), 5);
        assert_eq!(count(steps, LIGHTER), 1);
        assert!(steps.contains(&Step::new(LIGHT, LIGHTER)));
        assert!(!steps.iter().any(|s| s.at == plan.hole()));
        assert_eq!(plan.hole(), V3s16 { x: 9, ..LIGHT });
        // the charcoal is the column above the lighter
        for dy in 1..=5 {
            assert!(steps.contains(&Step::new(
                V3s16 {
                    y: LIGHT.y + dy,
                    ..LIGHT
                },
                CHARCOAL
            )));
        }
        assert_eq!(
            plan.pot,
            V3s16 {
                y: LIGHT.y + 7,
                ..LIGHT
            }
        );
        // the top step is where the feet are 4 above the ground, 3 from the
        // tower's center
        assert!(steps.contains(&Step::new(
            V3s16 {
                y: LIGHT.y + 3,
                z: LIGHT.z + 3,
                ..LIGHT
            },
            COBBLE
        )));
    }

    #[test]
    fn each_node_of_a_burner_has_a_neighbor_when_its_turn_comes() {
        let plan = coal_burner(LIGHT, 7);
        let mut placed = HashSet::new();
        for step in &plan.build {
            let p = step.at;
            let held = p.y == LIGHT.y - 1
                || [
                    V3s16 { y: p.y - 1, ..p },
                    V3s16 { x: p.x - 1, ..p },
                    V3s16 { x: p.x + 1, ..p },
                    V3s16 { z: p.z - 1, ..p },
                    V3s16 { z: p.z + 1, ..p },
                ]
                .iter()
                .any(|n| placed.contains(n));
            assert!(held, "{step:?}");
            // the charcoal falls if nothing is under it
            if step.item == CHARCOAL {
                assert!(placed.contains(&V3s16 { y: p.y - 1, ..p }), "{step:?}");
            }
            placed.insert(p);
        }
    }

    #[test]
    fn a_burner_is_read_at_its_lighter() {
        assert_eq!(burner_state(LIGHTER), Some(BurnerState::Unlit));
        assert_eq!(burner_state(COAL_LIGHTER_BURN), Some(BurnerState::Burning));
        assert_eq!(burner_state(ASH), Some(BurnerState::Ash));
        assert_eq!(burner_state(LIGHTER_BURN), None);
    }

    #[test]
    fn a_melting_pot_is_read_with_its_heat() {
        let mut metadata = NodeMetadata::default();
        metadata.fields.insert(
            "infotext".to_string(),
            b"\x1b(T@techage)Melting Pot active (heat=\x1bE7)".to_vec(),
        );
        let pot = melting_pot(LIGHT, MELTING_POT_ACTIVE, &metadata).unwrap();
        assert_eq!((pot.active, pot.heat), (true, 7));
        let pot = melting_pot(LIGHT, MELTING_POT, &NodeMetadata::default()).unwrap();
        assert_eq!((pot.active, pot.heat), (false, 0));
        assert!(melting_pot(LIGHT, COBBLE, &metadata).is_none());
    }

    #[test]
    fn a_page_of_the_melting_guide_is_read() {
        let form = "size[8,8]tabheader[0,0;tab;Menu,Guide;2;;true]\
            label[1,0.2;Melting Guide]container[1,1]\
            item_image_button[0,0;1,1;default:copper_ingot;b1;]\
            item_image_button[1,0;1,1;default:tin_ingot;b2;]\
            item_image_button[0,1;1,1;;b3;]\
            item_image_button[1,1;1,1;;b4;]\
            item_image[2.6,0;0.8,0.8;techage:meltingpot]\
            item_image_button[4,0.5;1,1;default:bronze_ingot 4;b5;]\
            label[2,2.2;\x1b(T@techage)Heat\x1bE: 4  /  \x1b(T@techage)Time\x1bE: 8 s]\
            label[2,4;Recipe 3 of 9]\
            button[2,5.5;1,1;priv;<<]button[3,5.5;1,1;next;>>]container_end[]";
        let page = guide_page(form).unwrap();
        assert_eq!((page.index, page.total), (3, 9));
        assert_eq!(
            page.recipe,
            MeltingRecipe {
                inputs: vec!["default:copper_ingot".into(), "default:tin_ingot".into()],
                output: "default:bronze_ingot".into(),
                count: 4,
                heat: 4,
                time: 8,
            }
        );
        assert!(guide_page("size[8,8]list[current_name;src;0,0;2,2;]").is_none());
    }

    #[test]
    fn a_gravel_sieve_is_read_with_its_stage() {
        let sieve = gravel_sieve(LIGHT, SIEVE, &NodeMetadata::default()).unwrap();
        assert_eq!((sieve.stage, sieve.src.as_ref()), (3, None));
        assert!(sieve.is_idle());
        let sieve = gravel_sieve(LIGHT, "techage:sieve1", &NodeMetadata::default()).unwrap();
        assert!(!sieve.is_idle());
        assert!(gravel_sieve(LIGHT, "techage:sieve4", &NodeMetadata::default()).is_none());
        assert!(gravel_sieve(LIGHT, "techage:auto_sieve3", &NodeMetadata::default()).is_none());
    }
}
