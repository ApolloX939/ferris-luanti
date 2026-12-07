//! TA2, the steam age: a steam engine that drives machines through axles.
//!
//! The engine is a firebox with a two-part boiler on it, a cylinder and a
//! flywheel beside, and a steam pipe from the top of the boiler into the
//! cylinder's left side. Coal (or charcoal) in the firebox heats the water
//! in the boiler (up to 10 buckets, put in by punching the boiler with a
//! water bucket); once it is hotter than 80 degrees, steam drives the
//! cylinder, and the flywheel, started with its form's button, gives up to
//! 25 ku to the axles on its right. A machine takes axle power on its front,
//! back, top or bottom. Pipes and axles join up with what is beside them as
//! they are placed, so they are built one after another from where they
//! start.
//!
//! [`steam_engine`] plans an engine with a line of axles to a machine,
//! placed so that each part faces the right way.

use std::time::Duration;

use ferris_luanti_proto::formspec::{Element, Formspec};
use ferris_luanti_proto::nodemeta::NodeMetadata;
use ferris_luanti_proto::wire::V3s16;

use super::super::{ModError, field, flatten, read_in, stacks};
use super::{Slot, Techage};
use crate::client::ClientError;
use crate::client::build::{Facing, Step};
use crate::command::ReplyTiming;
use crate::session::{AuthProvider, Session};

/// The firebox, under the boiler.
pub const FIREBOX: &str = "techage:firebox";

/// The firebox while it burns.
pub const FIREBOX_ON: &str = "techage:firebox_on";

/// The bottom of the boiler.
pub const BOILER_BASE: &str = "techage:boiler1";

/// The top of the boiler, which takes the water and has the form.
pub const BOILER_TOP: &str = "techage:boiler2";

/// The cylinder.
pub const CYLINDER: &str = "techage:cylinder";

/// The flywheel, a machine with a start/stop button.
pub const FLYWHEEL: &str = "techage:flywheel";

/// A steam pipe (it becomes `techage:steam_pipeA` where it bends).
pub const STEAM_PIPE: &str = "techage:steam_pipeS";

/// A drive axle.
pub const AXLE: &str = "techage:axle";

/// A bucket of water, for the boiler.
pub const WATER_BUCKET: &str = "bucket:bucket_water";

/// An empty bucket.
pub const EMPTY_BUCKET: &str = "bucket:bucket_empty";

/// A firebox, as the client sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Firebox {
    /// Where it is.
    pub pos: V3s16,
    /// Whether it burns.
    pub burning: bool,
    /// The fuel waiting to burn.
    pub fuel: Slot,
}

/// The firebox at `pos`, a node named `name` with `metadata`.
pub fn firebox(pos: V3s16, name: &str, metadata: &NodeMetadata) -> Option<Firebox> {
    let burning = match name {
        FIREBOX => false,
        FIREBOX_ON => true,
        _ => return None,
    };
    Some(Firebox {
        pos,
        burning,
        fuel: stacks(metadata, "fuel").into_iter().next().flatten(),
    })
}

/// A boiler, as its form shows it. Techage only keeps the form up to date
/// while a player has it open ([`Techage::watch`]) or punches it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Boiler {
    /// Where its top is.
    pub pos: V3s16,
    /// How many buckets of water it holds (not counting the one boiling).
    pub water: u32,
    /// The water's temperature, 20 to 100 degrees.
    pub temperature: u32,
}

/// The boiler whose top is at `pos`, a node named `name` with `metadata`:
/// the steam engine's, or the power station's
/// ([`ta3_power::BOILER_TOP`](super::ta3_power::BOILER_TOP)), which works
/// the same. `None` until it has a form.
pub fn boiler(pos: V3s16, name: &str, metadata: &NodeMetadata) -> Option<Boiler> {
    if name != BOILER_TOP && name != super::ta3_power::BOILER_TOP {
        return None;
    }
    let spec = Formspec::parse(field(metadata, "formspec")?);
    let mut elements = Vec::new();
    flatten(&spec.elements, &mut elements);
    let mut water = None;
    let mut temperature = None;
    for element in elements {
        match element {
            Element::ItemImage { item, .. } => {
                if let Some(count) = item.strip_prefix("default:water_source ") {
                    water = count.trim().parse().ok();
                }
            }
            Element::Image { texture, .. } => {
                if let Some(rest) = texture.strip_prefix("techage_form_temp_bg.png^[lowpart:") {
                    temperature = rest.split(':').next().and_then(|t| t.parse().ok());
                }
            }
            _ => {}
        }
    }
    Some(Boiler {
        pos,
        water: water?,
        temperature: temperature?,
    })
}

/// A steam engine to build, with a line of axles to a machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnginePlan {
    /// Where the firebox goes.
    pub firebox: V3s16,
    /// Where the boiler's top goes.
    pub boiler: V3s16,
    /// Where the cylinder goes.
    pub cylinder: V3s16,
    /// Where the flywheel goes.
    pub flywheel: V3s16,
    /// Where the machine the axles drive goes.
    pub machine: V3s16,
    /// In order: the firebox and boiler, the cylinder and flywheel (placed
    /// from their -z side, so their right is +x), the steam pipe from the
    /// boiler's top over and down into the cylinder, the axles along +x from
    /// the flywheel, and the machine (placed from its +x side, so it takes
    /// the axle on its back).
    pub build: Vec<Step>,
}

/// The plan of a steam engine with its firebox at `firebox`, all in a row
/// along +x at that height: the firebox, two nodes for the pipe, the
/// cylinder, the flywheel, `axles` axles and the machine `machine` (such as
/// `techage:ta2_grinder_pas`). The pipe goes up over the gap, 3 nodes above
/// the firebox.
pub fn steam_engine(firebox: V3s16, axles: u8, machine: &str) -> EnginePlan {
    let at = |dx: i16, dy: i16| V3s16 {
        x: firebox.x + dx,
        y: firebox.y + dy,
        z: firebox.z,
    };
    let cylinder = at(3, 0);
    let flywheel = at(4, 0);
    let machine_at = at(5 + i16::from(axles), 0);
    let mut build = vec![
        Step::new(firebox, FIREBOX),
        Step::new(at(0, 1), BOILER_BASE),
        Step::new(at(0, 2), BOILER_TOP),
        Step::new(cylinder, CYLINDER).facing(Facing::PlusZ),
        Step::new(flywheel, FLYWHEEL).facing(Facing::PlusZ),
    ];
    for (dx, dy) in [(0, 3), (1, 3), (2, 3), (2, 2), (2, 1), (2, 0)] {
        build.push(Step::new(at(dx, dy), STEAM_PIPE));
    }
    for n in 0..i16::from(axles) {
        build.push(Step::new(at(5 + n, 0), AXLE));
    }
    build.push(Step::new(machine_at, machine).facing(Facing::MinusX));
    EnginePlan {
        firebox,
        boiler: at(0, 2),
        cylinder,
        flywheel,
        machine: machine_at,
        build,
    }
}

impl<A: AuthProvider> Techage<'_, A> {
    /// The firebox at `pos`. `None` if the client has none there.
    #[must_use]
    pub fn firebox(&self, pos: V3s16) -> Option<Firebox> {
        read_in(self.client.session(), pos, firebox)
    }

    /// The boiler whose top is at `pos`. `None` if the client has none
    /// there, or it has no form yet.
    #[must_use]
    pub fn boiler(&self, pos: V3s16) -> Option<Boiler> {
        read_in(self.client.session(), pos, boiler)
    }

    /// Fills the boiler whose top is at `pos` with `buckets` buckets of
    /// water from the player's inventory, as a player does: punches it with
    /// each in turn (techage takes one at most every 0.3 seconds, and 10 in
    /// all) and keeps the empty buckets. Techage swaps the whole stack held
    /// for one empty bucket, so a bucket in a stack of more is first moved
    /// to a slot of its own. Returns the boiler.
    pub async fn fill_boiler(&mut self, pos: V3s16, buckets: u32) -> Result<Boiler, ClientError> {
        for _ in 0..buckets {
            let full = count_of(self.client.session(), WATER_BUCKET);
            self.one_bucket_alone().await?;
            self.client.wield_item(WATER_BUCKET).await?;
            self.client.punch_node(pos).await?;
            self.client
                .wait_until(ReplyTiming::default().limit, |s| {
                    count_of(s, WATER_BUCKET) < full
                })
                .await?;
            self.client.pause(Duration::from_millis(400)).await?;
        }
        self.client
            .wait_until(ReplyTiming::default().limit, |s| {
                read_in(s, pos, boiler).is_some()
            })
            .await?;
        self.boiler(pos).ok_or_else(|| ModError::NoAnswer.into())
    }

    /// Makes sure a water bucket is alone in its slot, moving one out of a
    /// stack of more into an empty slot of the main list.
    async fn one_bucket_alone(&mut self) -> Result<(), ClientError> {
        let Some(list) = self.client.session().inventory().list("main") else {
            return Err(ModError::NoItem.into());
        };
        if list
            .items
            .iter()
            .any(|s| s.name == WATER_BUCKET && s.count == 1)
        {
            return Ok(());
        }
        let from = list
            .items
            .iter()
            .position(|s| s.name == WATER_BUCKET)
            .ok_or(ModError::NoItem)?;
        let to = list
            .items
            .iter()
            .position(|s| s.is_empty())
            .ok_or(ModError::NoRoom)?;
        let (from, to) = (
            u32::try_from(from).map_err(|_| ModError::NoItem)?,
            u32::try_from(to).map_err(|_| ModError::NoRoom)?,
        );
        self.client.move_items(1, "main", from, "main", to).await?;
        let index = to as usize;
        self.client
            .wait_until(ReplyTiming::default().limit, |s| {
                s.inventory()
                    .item("main", index)
                    .is_some_and(|i| i.name == WATER_BUCKET)
            })
            .await
    }

    /// Puts up to `count` fuel from slot `from` of the player's main list
    /// into the firebox at `pos`, which starts it burning. Returns the
    /// firebox.
    pub async fn fuel_firebox(
        &mut self,
        pos: V3s16,
        from: u32,
        count: u16,
    ) -> Result<Firebox, ClientError> {
        self.firebox(pos).ok_or(ModError::NotAvailable)?;
        self.move_in(pos, "fuel", from, count).await?;
        self.firebox(pos).ok_or_else(|| ModError::NoAnswer.into())
    }

    /// Opens the form of the node at `pos` as a player does, with a right
    /// click: techage keeps the form of the last node a player opened up to
    /// date, so its figures (a boiler's temperature, a generator's power)
    /// can be read. Waits for the node to have a form.
    pub async fn watch(&mut self, pos: V3s16) -> Result<(), ClientError> {
        self.client.right_click(pos).await?;
        self.client
            .wait_until(ReplyTiming::default().limit, |s| {
                s.world()
                    .metadata(pos)
                    .and_then(|m| field(m, "formspec"))
                    .is_some_and(|f| !f.is_empty())
            })
            .await
    }

    /// Builds `plan` as a player does ([`Client::build`]).
    ///
    /// [`Client::build`]: crate::client::Client::build
    pub async fn build_steam_engine(&mut self, plan: &EnginePlan) -> Result<(), ClientError> {
        self.client.build(&plan.build, &[]).await
    }
}

/// How many of `item` the player's main list holds.
fn count_of<A: AuthProvider>(session: &Session<A>, item: &str) -> u32 {
    session.inventory().list("main").map_or(0, |list| {
        list.items
            .iter()
            .filter(|s| s.name == item)
            .map(|s| u32::from(s.count))
            .sum()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    const AT: V3s16 = V3s16 { x: 10, y: 5, z: -4 };

    fn metadata(fields: &[(&str, &str)]) -> NodeMetadata {
        let mut metadata = NodeMetadata::default();
        for (name, value) in fields {
            metadata
                .fields
                .insert((*name).to_string(), value.as_bytes().to_vec());
        }
        metadata
    }

    #[test]
    fn a_steam_engine_is_planned_in_a_row() {
        let plan = steam_engine(AT, 2, "techage:ta2_grinder_pas");
        let at = |dx: i16, dy: i16| V3s16 {
            x: AT.x + dx,
            y: AT.y + dy,
            ..AT
        };
        assert_eq!(
            (plan.boiler, plan.cylinder, plan.flywheel, plan.machine),
            (at(0, 2), at(3, 0), at(4, 0), at(7, 0))
        );
        let steps = &plan.build;
        assert_eq!(
            steps.iter().map(|s| s.at).collect::<HashSet<_>>().len(),
            steps.len()
        );
        assert_eq!(steps.iter().filter(|s| s.item == STEAM_PIPE).count(), 6);
        assert_eq!(steps.iter().filter(|s| s.item == AXLE).count(), 2);
        // the pipe ends beside the cylinder, on its left as placed
        let last_pipe = steps.iter().rfind(|s| s.item == STEAM_PIPE).unwrap();
        assert_eq!(last_pipe.at, at(2, 0));
        let cylinder = steps.iter().find(|s| s.item == CYLINDER).unwrap();
        assert_eq!(cylinder.facing, Some(Facing::PlusZ));
        let machine = steps.last().unwrap();
        assert_eq!(
            (machine.item.as_str(), machine.facing),
            ("techage:ta2_grinder_pas", Some(Facing::MinusX))
        );
        // each pipe and axle is placed beside the one before
        let mut placed = HashSet::new();
        for step in steps {
            let p = step.at;
            let held = p.y == AT.y
                || [
                    V3s16 { y: p.y - 1, ..p },
                    V3s16 { y: p.y + 1, ..p },
                    V3s16 { x: p.x - 1, ..p },
                    V3s16 { x: p.x + 1, ..p },
                ]
                .iter()
                .any(|n| placed.contains(n));
            assert!(held, "{step:?}");
            placed.insert(p);
        }
    }

    #[test]
    fn a_boiler_is_read_from_its_form() {
        let form = "size[5,3]box[0,-0.1;4.8,0.5;#c6e8ff]label[1.5,-0.1;Water Boiler]\
            box[1,1.5;0.85,0.9;#808080]item_image[1,1.5;1,1;default:water_source 7]\
            tooltip[1,1.5;1,1;punch;#0C3D32;#FFFFFF]\
            image[3,1.0;1,2;techage_form_temp_bg.png^[lowpart:90:techage_form_temp_fg.png]";
        let read = boiler(AT, BOILER_TOP, &metadata(&[("formspec", form)])).unwrap();
        assert_eq!((read.water, read.temperature), (7, 90));
        assert!(boiler(AT, BOILER_TOP, &NodeMetadata::default()).is_none());
        assert!(boiler(AT, BOILER_BASE, &metadata(&[("formspec", form)])).is_none());
    }

    #[test]
    fn a_firebox_is_read() {
        let read = firebox(AT, FIREBOX_ON, &NodeMetadata::default()).unwrap();
        assert!(read.burning);
        assert_eq!(read.fuel, None);
        assert!(
            !firebox(AT, FIREBOX, &NodeMetadata::default())
                .unwrap()
                .burning
        );
        assert!(firebox(AT, CYLINDER, &NodeMetadata::default()).is_none());
    }
}
