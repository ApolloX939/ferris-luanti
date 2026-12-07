//! TA3 power: electricity from a coal power station, carried by cables to
//! machines, accu boxes that store it, and a power terminal that shows the
//! network's figures.
//!
//! The power station is a firebox (which opens a fire hole in front of it),
//! a two-part boiler on it, a turbine with the generator on its right, and a
//! cooler, joined by steam pipes in a loop: from the boiler's top into the
//! turbine's left, from the turbine's top into the cooler, and from the
//! cooler back into the boiler's base. The boiler takes water as the steam
//! engine's does; once it is hotter than 80 degrees the generator, started
//! with its form's button, gives up to 80 ku on its right. Cables join up
//! with what is beside them as they are placed; a junction box branches
//! them. An accu box takes the cable on its right, a power terminal on its
//! back.
//!
//! [`power_station`] plans a power station in a row, and [`power_grid`] a
//! junction box beside its generator with an accu box, a power terminal and
//! a lamp on it.

use ferris_luanti_proto::formspec::{Element, Formspec};
use ferris_luanti_proto::nodemeta::NodeMetadata;
use ferris_luanti_proto::wire::V3s16;

use super::super::{ModError, field, plain, read_in, stacks};
use super::steam_age::STEAM_PIPE;
use super::ta2_power::{CABLE, LAMP};
use super::{Power, Slot, Techage};
use crate::client::ClientError;
use crate::client::build::{Facing, Step};
use crate::session::AuthProvider;

/// The power station's firebox.
pub const FIREBOX: &str = "techage:coalfirebox";

/// The fire hole the firebox opens in front of it, while it is out.
pub const FIREHOLE: &str = "techage:coalfirehole";

/// The fire hole while the firebox burns.
pub const FIREHOLE_ON: &str = "techage:coalfirehole_on";

/// The bottom of the power station's boiler, which takes the pipe from the
/// cooler on its front.
pub const BOILER_BASE: &str = "techage:coalboiler_base";

/// The top of the power station's boiler, which takes the water, has the
/// form, and gives steam on its front.
pub const BOILER_TOP: &str = "techage:coalboiler_top";

/// The turbine, which takes steam on its left and gives it on its top.
pub const TURBINE: &str = "techage:turbine";

/// The cooler, with pipes on its left and right.
pub const COOLER: &str = "techage:cooler";

/// The generator, a machine with a start/stop button.
pub const GENERATOR: &str = "techage:generator";

/// A junction box, as it is placed (it becomes
/// `techage:electric_junction<n>` by what it joins).
pub const JUNCTION_BOX: &str = "techage:electric_junction0";

/// An accu box, which stores power.
pub const ACCU_BOX: &str = "techage:ta3_akku";

/// A power terminal, which shows a network's figures.
pub const POWER_TERMINAL: &str = "techage:ta3_power_terminal";

/// The power station's firebox, as the client sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoalFirebox {
    /// Where it is.
    pub pos: V3s16,
    /// The fuel waiting to burn.
    pub fuel: Slot,
}

/// The power station's firebox at `pos`, a node named `name` with
/// `metadata`.
pub fn coal_firebox(pos: V3s16, name: &str, metadata: &NodeMetadata) -> Option<CoalFirebox> {
    (name == FIREBOX).then(|| CoalFirebox {
        pos,
        fuel: stacks(metadata, "fuel").into_iter().next().flatten(),
    })
}

/// What an accu box's form shows, for the whole network's storage. Techage
/// only keeps the form up to date while a player has it open
/// ([`Techage::watch`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Storage {
    /// Where it is.
    pub pos: V3s16,
    /// The power going into storage, in ku: less than 0 when it gives power
    /// out.
    pub charging: i32,
    /// How much it holds, in kud (ku for a day).
    pub capacity: u32,
    /// How full it is, in percent.
    pub percent: u32,
}

/// The accu box at `pos`, a node named `name` with `metadata`. `None` until
/// it has a form.
pub fn accu_box(pos: V3s16, name: &str, metadata: &NodeMetadata) -> Option<Storage> {
    if name != ACCU_BOX {
        return None;
    }
    let bars = bars(&Formspec::parse(field(metadata, "formspec")?).elements);
    let (charging, capacity, percent) = storage_in(&bars)?;
    Some(Storage {
        pos,
        charging,
        capacity,
        percent,
    })
}

/// What a power terminal's status tab shows about its network. Techage only
/// keeps it up to date while a player has the form open
/// ([`Techage::watch`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NetworkData {
    /// Where the terminal is.
    pub pos: V3s16,
    /// What the generators give, and the most they can.
    pub generators: Power,
    /// What the consumers take, and the most there is for them.
    pub consumers: Power,
    /// The power going into storage, in ku: less than 0 when it gives power
    /// out.
    pub charging: i32,
    /// How much the storage holds, in kud.
    pub capacity: u32,
    /// How full the storage is, in percent.
    pub percent: u32,
    /// How many nodes the network has (junction boxes count, cables not).
    pub nodes: u32,
    /// How many generators.
    pub generator_count: u32,
    /// How many consumers.
    pub consumer_count: u32,
    /// How many storage systems.
    pub storage_count: u32,
}

/// The power terminal at `pos`, a node named `name` with `metadata`. `None`
/// until its form shows the status tab.
pub fn power_terminal(pos: V3s16, name: &str, metadata: &NodeMetadata) -> Option<NetworkData> {
    if name != POWER_TERMINAL {
        return None;
    }
    let spec = Formspec::parse(field(metadata, "formspec")?);
    let bars = bars(&spec.elements);
    let power = |title: &str| {
        let values = ku_values(bars.iter().find(|(t, _)| t == title)?.1.as_slice());
        Some(Power {
            max: u32::try_from(*values.first()?).ok()?,
            current: u32::try_from(*values.get(1)?).ok()?,
        })
    };
    let (charging, capacity, percent) = storage_in(&bars)?;
    // the rows below: a label, then its number in a label of its own
    let labels: Vec<String> = spec
        .elements
        .iter()
        .filter_map(|e| match e {
            Element::Label { text, .. } => Some(plain(text)),
            _ => None,
        })
        .collect();
    let row = |start: &str| {
        let at = labels.iter().position(|l| l.starts_with(start))?;
        labels.get(at + 1)?.trim().parse().ok()
    };
    Some(NetworkData {
        pos,
        generators: power("Generator")?,
        consumers: power("Consumer")?,
        charging,
        capacity,
        percent,
        nodes: row("Number of network nodes")?,
        generator_count: row("Number of generators")?,
        consumer_count: row("Number of consumers")?,
        storage_count: row("Number of storage systems")?,
    })
}

/// The bars of a power form: each container's title (its first label) and
/// the texts of its other labels.
fn bars(elements: &[Element]) -> Vec<(String, Vec<String>)> {
    elements
        .iter()
        .filter_map(|e| match e {
            Element::Container { elements, .. } => {
                let mut labels = elements.iter().filter_map(|e| match e {
                    Element::Label { text, .. } => Some(plain(text)),
                    _ => None,
                });
                Some((labels.next()?, labels.collect()))
            }
            _ => None,
        })
        .collect()
}

/// The numbers of labels such as `-5 ku`.
fn ku_values(labels: &[String]) -> Vec<i32> {
    labels
        .iter()
        .filter_map(|l| number_before(l, "ku"))
        .collect()
}

/// The number in `label` before ` unit`, rounded.
fn number_before(label: &str, unit: &str) -> Option<i32> {
    let value: f64 = label.strip_suffix(unit)?.trim().parse().ok()?;
    // the forms round already; this only drops a ".0"
    #[allow(clippy::cast_possible_truncation)]
    Some(value.round() as i32)
}

/// The charging (ku), capacity (kud) and percent of the Charging and
/// Storage bars.
fn storage_in(bars: &[(String, Vec<String>)]) -> Option<(i32, u32, u32)> {
    let bar = |title: &str| bars.iter().find(|(t, _)| t == title).map(|(_, l)| l);
    let charging = *ku_values(bar("Charging")?).first()?;
    let storage = bar("Storage")?;
    let capacity = storage.iter().find_map(|l| number_before(l, "kud"))?;
    let percent = storage.iter().find_map(|l| number_before(l, "%"))?;
    Some((
        charging,
        u32::try_from(capacity).ok()?,
        u32::try_from(percent).ok()?,
    ))
}

/// A power station to build.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PowerStationPlan {
    /// Where the firebox goes.
    pub firebox: V3s16,
    /// Where its fire hole comes, which must stay free.
    pub firehole: V3s16,
    /// Where the boiler's top goes.
    pub boiler: V3s16,
    /// Where the turbine goes.
    pub turbine: V3s16,
    /// Where the generator goes.
    pub generator: V3s16,
    /// Where the cooler goes.
    pub cooler: V3s16,
    /// In order: the firebox (placed from its -z side, where its fire hole
    /// comes), the boiler's base and top (their fronts toward the pipes),
    /// the turbine and generator (placed from their -z side, so the
    /// generator is on the turbine's right), the pipe from the boiler's top
    /// into the turbine, the pipe up from the turbine, the cooler, and the
    /// pipe from the cooler over the top and down into the boiler's base.
    pub build: Vec<Step>,
}

/// The plan of a power station with its firebox at `firebox`, in a row
/// along +x at that height, as techage's own plan has it: a pipe 1 node to
/// the -x, the firebox, a pipe, a pipe, the turbine, the generator (with the
/// cooler 2 nodes over it) and a pipe; the pipes go up to 3 nodes above the
/// firebox. The fire hole comes in front of the firebox, at -z.
pub fn power_station(firebox: V3s16) -> PowerStationPlan {
    let at = |dx: i16, dy: i16| V3s16 {
        x: firebox.x + dx,
        y: firebox.y + dy,
        z: firebox.z,
    };
    let turbine = at(3, 0);
    let generator = at(4, 0);
    let cooler = at(4, 2);
    let mut build = vec![
        Step::new(firebox, FIREBOX).facing(Facing::PlusZ),
        Step::new(at(0, 1), BOILER_BASE).facing(Facing::PlusX),
        Step::new(at(0, 2), BOILER_TOP).facing(Facing::MinusX),
        Step::new(turbine, TURBINE).facing(Facing::PlusZ),
        Step::new(generator, GENERATOR).facing(Facing::PlusZ),
    ];
    let pipe = |build: &mut Vec<Step>, run: &[(i16, i16)]| {
        for &(dx, dy) in run {
            build.push(Step::new(at(dx, dy), STEAM_PIPE));
        }
    };
    // from the boiler's top into the turbine's left
    pipe(&mut build, &[(1, 2), (2, 2), (2, 1), (2, 0)]);
    // up from the turbine to the cooler
    pipe(&mut build, &[(3, 1), (3, 2)]);
    build.push(Step::new(cooler, COOLER).facing(Facing::PlusZ));
    // from the cooler over the top and down into the boiler's base
    pipe(
        &mut build,
        &[
            (5, 2),
            (5, 3),
            (4, 3),
            (3, 3),
            (2, 3),
            (1, 3),
            (0, 3),
            (-1, 3),
            (-1, 2),
            (-1, 1),
        ],
    );
    PowerStationPlan {
        firebox,
        firehole: V3s16 {
            z: firebox.z - 1,
            ..firebox
        },
        boiler: at(0, 2),
        turbine,
        generator,
        cooler,
        build,
    }
}

/// A small network to build beside a generator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GridPlan {
    /// Where the junction box goes.
    pub junction: V3s16,
    /// Where the accu box goes.
    pub accu: V3s16,
    /// Where the power terminal goes.
    pub terminal: V3s16,
    /// Where the lamp goes.
    pub lamp: V3s16,
    /// In order: a cable from the generator to the junction box, the
    /// junction box, and a cable from it to each of the accu box (+x), the
    /// power terminal (-z) and the lamp (+z), each placed after its cable
    /// and facing as [`power_grid`] says.
    pub build: Vec<Step>,
}

/// The plan of a network beside the generator at `generator`, whose right
/// is +x, on its floor: a cable to a junction box 2 nodes to the +x, and
/// from it a cable to an accu box 2 nodes on (placed from its +z side, so
/// its right meets the cable), a cable to a power terminal 2 nodes to the -z
/// (placed from its -z side, so its back meets the cable), and a cable to a
/// lamp 2 nodes to the +z.
pub fn power_grid(generator: V3s16) -> GridPlan {
    let at = |dx: i16, dz: i16| V3s16 {
        x: generator.x + dx,
        z: generator.z + dz,
        ..generator
    };
    let junction = at(2, 0);
    let accu = at(4, 0);
    let terminal = at(2, -2);
    let lamp = at(2, 2);
    let build = vec![
        Step::new(at(1, 0), CABLE),
        Step::new(junction, JUNCTION_BOX),
        Step::new(at(3, 0), CABLE),
        Step::new(accu, ACCU_BOX).facing(Facing::MinusZ),
        Step::new(at(2, -1), CABLE),
        Step::new(terminal, POWER_TERMINAL).facing(Facing::PlusZ),
        Step::new(at(2, 1), CABLE),
        Step::new(lamp, LAMP),
    ];
    GridPlan {
        junction,
        accu,
        terminal,
        lamp,
        build,
    }
}

impl<A: AuthProvider> Techage<'_, A> {
    /// The power station's firebox at `pos`. `None` if the client has none
    /// there.
    #[must_use]
    pub fn coal_firebox(&self, pos: V3s16) -> Option<CoalFirebox> {
        read_in(self.client.session(), pos, coal_firebox)
    }

    /// Puts up to `count` fuel from slot `from` of the player's main list
    /// into the power station's firebox at `pos`, which starts it burning.
    /// Returns the firebox.
    pub async fn fuel_coal_firebox(
        &mut self,
        pos: V3s16,
        from: u32,
        count: u16,
    ) -> Result<CoalFirebox, ClientError> {
        self.coal_firebox(pos).ok_or(ModError::NotAvailable)?;
        self.move_in(pos, "fuel", from, count).await?;
        self.coal_firebox(pos)
            .ok_or_else(|| ModError::NoAnswer.into())
    }

    /// The accu box at `pos`. `None` if the client has none there, or it
    /// has no form yet.
    #[must_use]
    pub fn accu_box(&self, pos: V3s16) -> Option<Storage> {
        read_in(self.client.session(), pos, accu_box)
    }

    /// The network data of the power terminal at `pos`. `None` if the
    /// client has none there, or its form does not show the status tab.
    #[must_use]
    pub fn power_terminal(&self, pos: V3s16) -> Option<NetworkData> {
        read_in(self.client.session(), pos, power_terminal)
    }

    /// Builds `plan` as a player does ([`Client::build`]).
    ///
    /// [`Client::build`]: crate::client::Client::build
    pub async fn build_power_station(
        &mut self,
        plan: &PowerStationPlan,
    ) -> Result<(), ClientError> {
        self.client.build(&plan.build, &[plan.firehole]).await
    }

    /// Builds `plan` as a player does ([`Client::build`]).
    ///
    /// [`Client::build`]: crate::client::Client::build
    pub async fn build_power_grid(&mut self, plan: &GridPlan) -> Result<(), ClientError> {
        self.client.build(&plan.build, &[]).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    const AT: V3s16 = V3s16 { x: 3, y: 8, z: -2 };

    fn metadata(fields: &[(&str, &str)]) -> NodeMetadata {
        let mut metadata = NodeMetadata::default();
        for (name, value) in fields {
            metadata
                .fields
                .insert((*name).to_string(), value.as_bytes().to_vec());
        }
        metadata
    }

    /// Each step off the floor is beside one placed before it (or the
    /// nodes in `already`), so there is something to place it against.
    fn held(steps: &[Step], floor: i16, already: &[V3s16]) {
        let mut placed: HashSet<V3s16> = already.iter().copied().collect();
        for step in steps {
            let p = step.at;
            let beside = [
                V3s16 { y: p.y - 1, ..p },
                V3s16 { y: p.y + 1, ..p },
                V3s16 { x: p.x - 1, ..p },
                V3s16 { x: p.x + 1, ..p },
                V3s16 { z: p.z - 1, ..p },
                V3s16 { z: p.z + 1, ..p },
            ];
            assert!(
                p.y == floor || beside.iter().any(|n| placed.contains(n)),
                "{step:?}"
            );
            placed.insert(p);
        }
    }

    #[test]
    fn a_power_station_is_planned_as_techages_plan_has_it() {
        let plan = power_station(AT);
        let at = |dx: i16, dy: i16| V3s16 {
            x: AT.x + dx,
            y: AT.y + dy,
            ..AT
        };
        assert_eq!(
            (plan.boiler, plan.turbine, plan.generator, plan.cooler),
            (at(0, 2), at(3, 0), at(4, 0), at(4, 2))
        );
        assert_eq!(plan.firehole, V3s16 { z: AT.z - 1, ..AT });
        let steps = &plan.build;
        assert_eq!(
            steps.iter().map(|s| s.at).collect::<HashSet<_>>().len(),
            steps.len()
        );
        assert!(steps.iter().all(|s| s.at != plan.firehole));
        assert_eq!(steps.iter().filter(|s| s.item == STEAM_PIPE).count(), 16);
        let facing = |item: &str| steps.iter().find(|s| s.item == item).unwrap().facing;
        assert_eq!(facing(BOILER_BASE), Some(Facing::PlusX));
        assert_eq!(facing(BOILER_TOP), Some(Facing::MinusX));
        assert_eq!(facing(TURBINE), Some(Facing::PlusZ));
        assert_eq!(facing(GENERATOR), Some(Facing::PlusZ));
        held(steps, AT.y, &[]);
        // each pipe run goes on from the one before it, so each pipe joins
        // the last
        let pipes: Vec<V3s16> = steps
            .iter()
            .filter(|s| s.item == STEAM_PIPE)
            .map(|s| s.at)
            .collect();
        for (i, pair) in pipes.windows(2).enumerate() {
            let d = (pair[1].x - pair[0].x).abs() + (pair[1].y - pair[0].y).abs();
            // the runs start at pipes 4 and 6
            assert!(d == 1 || i == 3 || i == 5, "{pair:?}");
        }
    }

    #[test]
    fn a_power_grid_is_planned_round_a_junction_box() {
        let plan = power_grid(AT);
        let at = |dx: i16, dz: i16| V3s16 {
            x: AT.x + dx,
            z: AT.z + dz,
            ..AT
        };
        assert_eq!(
            (plan.junction, plan.accu, plan.terminal, plan.lamp),
            (at(2, 0), at(4, 0), at(2, -2), at(2, 2))
        );
        let facing = |item: &str| plan.build.iter().find(|s| s.item == item).unwrap().facing;
        assert_eq!(facing(ACCU_BOX), Some(Facing::MinusZ));
        assert_eq!(facing(POWER_TERMINAL), Some(Facing::PlusZ));
        held(&plan.build, AT.y, &[AT]);
    }

    #[test]
    fn an_accu_box_is_read_from_its_form() {
        let form = "size[6.3,4]box[0,-0.1;6.1,0.5;#c6e8ff]\
            label[0.2,-0.1;\u{1b}(c@#000000)TA3 Accu Box\u{1b}(c@#ffffff)]\
            container[0.0,0.8]box[0,0;2.3,3.3;#395c74]label[0.2,0;Charging]\
            image[0,0.5;1,3;techage_form_level_charge.png]label[0.75,1.2;12 ku]container_end[]\
            container[3.8,0.8]box[0,0;2.3,3.3;#395c74]label[0.2,0;Storage]\
            label[0.7,0.4;3 kud]image[0,0.5;1,3;techage_form_level_bg.png]\
            label[0.7,2.5;7 %]container_end[]\
            image_button[2.7,2;1,1;techage_inv_button_on.png;state_button;]";
        let read = accu_box(AT, ACCU_BOX, &metadata(&[("formspec", form)])).unwrap();
        assert_eq!((read.charging, read.capacity, read.percent), (12, 3, 7));
        assert!(accu_box(AT, POWER_TERMINAL, &metadata(&[("formspec", form)])).is_none());
        assert!(accu_box(AT, ACCU_BOX, &NodeMetadata::default()).is_none());
    }

    #[test]
    fn a_power_terminal_is_read_from_its_status_tab() {
        let bar = |x: f32, title: &str, labels: &str| {
            format!(
                "container[{x},0.7]box[0,0;2.3,3.3;#395c74]label[0.2,0;{title}]{labels}container_end[]"
            )
        };
        let form = format!(
            "size[10,8]tabheader[0,0;tab;status,console;1;;true]\
             box[0,-0.1;9.8,0.5;#c6e8ff]label[0.2,-0.1;Network Data]label[9.5,-0.1;*]{}{}{}{}\
             box[0,4.6;9.8,0.4;#395c74]label[0.2,4.6;Number of network nodes:]label[8.5,4.6;5]\
             box[0,5.2;9.8,0.4;#395c74]label[0.2,5.2;Number of generators:]label[8.5,5.2;1]\
             box[0,5.8;9.8,0.4;#395c74]label[0.2,5.8;Number of consumers:]label[8.5,5.8;2]\
             box[0,6.4;9.8,0.4;#395c74]label[0.2,6.4;Number of storage systems:]label[8.5,6.4;1]",
            bar(
                0.0,
                "Generator",
                "label[0.7,0.4;80 ku]image[0,0.5;1,3;x.png]label[0.7,2.0;21 ku]"
            ),
            bar(
                2.5,
                "Consumer",
                "label[0.7,0.4;80 ku]image[0,0.5;1,3;x.png]label[0.7,2.6;1 ku]"
            ),
            bar(
                5.0,
                "Charging",
                "image[0,0.5;1,3;x.png]label[0.75,1.0;-20 ku]"
            ),
            bar(
                7.5,
                "Storage",
                "label[0.7,0.4;3 kud]image[0,0.5;1,3;x.png]label[0.7,2.8;0 %]"
            ),
        );
        let read = power_terminal(AT, POWER_TERMINAL, &metadata(&[("formspec", &form)])).unwrap();
        assert_eq!(
            (read.generators, read.consumers),
            (
                Power {
                    current: 21,
                    max: 80
                },
                Power {
                    current: 1,
                    max: 80
                }
            )
        );
        assert_eq!((read.charging, read.capacity, read.percent), (-20, 3, 0));
        assert_eq!(
            (
                read.nodes,
                read.generator_count,
                read.consumer_count,
                read.storage_count
            ),
            (5, 1, 2, 1)
        );
    }
}
