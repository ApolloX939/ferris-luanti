//! The machines of the `techage` modpack, through its five ages: TA1 (iron)
//! to TA5 (future).
//!
//! Most of techage's machines share one way of working: each is stopped,
//! running, standing by (nothing to do), blocked (no room for what it
//! makes), without power, or at fault, and its form has a button that starts
//! and stops it, whose image shows the state. Its infotext names it, with its
//! number from TA3 on (by which other machines send it commands), and says
//! what it is doing, sometimes why. A [`Machine`] is that, read from the map
//! the client has: techage keeps much of a machine's data on the server
//! only, but the state, form and lists are in its node metadata.
//!
//! TA1's structures, a charcoal pile and a coal burner with its melting
//! pot, are in [`iron_age`]: plans the player builds with
//! [`Client::build`](crate::client::Client::build), and readers of what they
//! become. TA2's steam engine, which drives machines through axles, is in
//! [`steam_age`]; the gearbox, the TA2 generator, the clutch and the winch
//! that stores power by lifting a weight chest are in [`ta2_power`]. TA3's
//! electricity, a coal power station with cables, accu boxes and a power
//! terminal, is in [`ta3_power`]; TA4's power sources are in [`ta4_power`], and its thermal
//! energy storage in [`ta4_storage`]. Hydrogen, made by an electrolyzer and
//! turned back into power by a fuel cell, is in [`hydrogen`], and the TA5 teleport blocks, which are paired
//! by name, are in [`teleport`]. Recipes for autocrafters and the
//! recipe block are in [`recipes`], and water from the sea into a tank in [`liquids`]. The furnace heater and the industrial furnace it
//! heats are in [`furnace`]. The TA4 move and turn controllers are in
//! [`controllers`].

pub mod controllers;
pub mod furnace;
pub mod hydrogen;
pub mod iron_age;
pub mod liquids;
pub mod recipes;
pub mod steam_age;
pub mod ta2_power;
pub mod ta3_power;
pub mod ta4_power;
pub mod ta4_storage;
pub mod teleport;

use ferris_luanti_proto::nodemeta::NodeMetadata;
use ferris_luanti_proto::wire::V3s16;

use ferris_luanti_proto::formspec::{Element, Formspec};
use ferris_luanti_proto::inventory::{InventoryAction, InventoryLocation, ItemStack};

use super::{ModError, NODE_FORM, field, flatten, plain, read_in, stacks};
use crate::client::{Client, ClientError};
use crate::command::ReplyTiming;
use crate::session::{AuthProvider, Session};
pub use iron_age::{PilePlan, PileState, charcoal_pile, pile_state};

/// The mods of the techage modpack, whose nodes' names start with theirs.
const MODPACK: [&str; 10] = [
    "techage",
    "signs_bot",
    "hyperloop",
    "minecart",
    "towercrane",
    "ta4_addons",
    "ta4_jetpack",
    "autobahn",
    "compost",
    "techpack_stairway",
];

/// The start/stop button of a machine's form.
const STATE_BUTTON: &str = "state_button";

/// What a techage machine is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MachineState {
    /// It works.
    Running,
    /// It has no room for what it makes.
    Blocked,
    /// It has nothing to do, such as no input.
    Standby,
    /// It is started but has no power.
    NoPower,
    /// Something is wrong that the player can put right, such as the wrong
    /// input.
    Fault,
    /// It is turned off.
    Stopped,
}

impl MachineState {
    /// Each state by the image of the start/stop button that shows it.
    const IMAGES: [(&str, Self); 6] = [
        ("techage_inv_button_on.png", Self::Running),
        ("techage_inv_button_warning.png", Self::Blocked),
        ("techage_inv_button_standby.png", Self::Standby),
        ("techage_inv_button_nopower.png", Self::NoPower),
        ("techage_inv_button_error.png", Self::Fault),
        ("techage_inv_button_off.png", Self::Stopped),
    ];
}

/// A slot of a list: an item and how many, `None` if it is empty.
pub type Slot = Option<(String, u16)>;

/// A techage machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Machine {
    /// Where it is.
    pub pos: V3s16,
    /// Its node's name, such as `techage:ta2_grinder_pas`.
    pub node: String,
    /// Its age, 1 to 5, from its node's name (`techage:ta3_...`). `None` for
    /// a node whose name does not say.
    pub age: Option<u8>,
    /// Its number, by which other machines send it commands. TA2 machines
    /// have none.
    pub number: Option<String>,
    /// What it says it is doing, after its name and number in its infotext,
    /// such as `running` or `no power`.
    pub status: String,
    /// Its state, from the image of its form's start/stop button. `None` if
    /// its form has none.
    pub state: Option<MachineState>,
    /// Its lists by name, such as `src` and `dst`, slot by slot: an item and
    /// how many, `None` for an empty slot.
    pub lists: Vec<(String, Vec<Slot>)>,
    /// What a generator's form shows of its power. `None` if it shows none.
    /// Techage only keeps a form up to date while a player has it open
    /// ([`Techage::watch`]).
    pub power: Option<Power>,
}

/// The power a generator's form shows, in ku.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Power {
    /// What it provides now.
    pub current: u32,
    /// The most it can.
    pub max: u32,
}

impl Machine {
    /// The list `name`, slot by slot. `None` if it has none.
    #[must_use]
    pub fn list(&self, name: &str) -> Option<&[Slot]> {
        self.lists
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, l)| l.as_slice())
    }
}

/// Reads a techage machine from its node name and metadata: a node of
/// `techage` (or a mod of its modpack) whose infotext reads `<name>
/// <number>: <status>` or whose form has a start/stop button. `None` if
/// the node is not one.
#[must_use]
pub fn machine(pos: V3s16, name: &str, metadata: &NodeMetadata) -> Option<Machine> {
    let (owner, rest) = name.split_once(':')?;
    if !MODPACK.contains(&owner) {
        return None;
    }
    let infotext = plain(field(metadata, "infotext").unwrap_or(""));
    let first = infotext.lines().next().unwrap_or("");
    // `<name> <number>: <status>`, the number `-` in TA2
    let named = first.split_once(": ").and_then(|(head, status)| {
        let (_, number) = head.rsplit_once(' ')?;
        let digits = !number.is_empty() && number.chars().all(|c| c.is_ascii_digit());
        (digits || number == "-").then(|| (digits.then(|| number.to_string()), status))
    });
    let formspec = field(metadata, "formspec");
    let state = formspec.and_then(state_in);
    if named.is_none() && state.is_none() {
        return None;
    }
    let (number, status) = named.unwrap_or((None, first));
    let age = rest
        .strip_prefix("ta")
        .and_then(|r| r.split_once('_'))
        .and_then(|(n, _)| n.parse().ok())
        .filter(|n| (1..=5).contains(n));
    Some(Machine {
        pos,
        node: name.to_string(),
        age,
        number,
        status: status.to_string(),
        state,
        lists: metadata
            .inventory
            .lists()
            .iter()
            .map(|l| (l.name.clone(), stacks(metadata, &l.name)))
            .collect(),
        power: formspec.and_then(power_in),
    })
}

/// The power bar of a generator's form: two labels `<n> ku`, the most it
/// can provide, then what it provides.
fn power_in(formspec: &str) -> Option<Power> {
    let spec = Formspec::parse(formspec);
    let mut elements = Vec::new();
    flatten(&spec.elements, &mut elements);
    let mut values = elements.into_iter().filter_map(|element| match element {
        Element::Label { text, .. } => plain(text).strip_suffix(" ku")?.trim().parse().ok(),
        _ => None,
    });
    Some(Power {
        max: values.next()?,
        current: values.next()?,
    })
}

/// The bars of a power form: each container's title (its first label) and
/// the texts of its other labels.
pub(crate) fn bars(elements: &[Element]) -> Vec<(String, Vec<String>)> {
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
pub(crate) fn ku_values(labels: &[String]) -> Vec<i32> {
    labels
        .iter()
        .filter_map(|l| number_before(l, "ku"))
        .collect()
}

/// The number in `label` before ` unit`, rounded.
pub(crate) fn number_before(label: &str, unit: &str) -> Option<i32> {
    let value: f64 = label.strip_suffix(unit)?.trim().parse().ok()?;
    // the forms round already; this only drops a ".0"
    #[allow(clippy::cast_possible_truncation)]
    Some(value.round() as i32)
}

/// The charging (ku), capacity (kud) and percent of the Charging and
/// Storage bars.
pub(crate) fn storage_in(bars: &[(String, Vec<String>)]) -> Option<(i32, u32, u32)> {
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

/// The power bar titled `title` among `bars`: its two `<n> ku` labels, the
/// most there can be, then what there is.
pub(crate) fn bar_power(bars: &[(String, Vec<String>)], title: &str) -> Option<Power> {
    let values = ku_values(bars.iter().find(|(t, _)| t == title)?.1.as_slice());
    Some(Power {
        max: u32::try_from(*values.first()?).ok()?,
        current: u32::try_from(*values.get(1)?).ok()?,
    })
}

/// Slot `index` of `list` of the node at `pos`, as `session` sees it.
fn node_slot<A: AuthProvider>(session: &Session<A>, pos: V3s16, list: &str, index: usize) -> Slot {
    let metadata = session.world().metadata(pos)?;
    stacks(metadata, list).get(index)?.clone()
}

/// The state a machine's form shows on its start/stop button.
fn state_in(formspec: &str) -> Option<MachineState> {
    let spec = Formspec::parse(formspec);
    let mut elements = Vec::new();
    flatten(&spec.elements, &mut elements);
    elements.into_iter().find_map(|element| match element {
        Element::ImageButton { texture, name, .. } if name == STATE_BUTTON => MachineState::IMAGES
            .iter()
            .find_map(|(image, state)| texture.starts_with(image).then_some(*state)),
        _ => None,
    })
}

/// What the `techage` modpack's machines offer. See
/// [`mods::techage`](crate::mods::techage).
pub struct Techage<'a, A> {
    client: &'a mut Client<A>,
}

impl<'a, A: AuthProvider> Techage<'a, A> {
    pub(crate) fn new(client: &'a mut Client<A>) -> Self {
        Self { client }
    }

    /// The techage machine at `pos`. `None` if the client has none there.
    #[must_use]
    pub fn machine(&self, pos: V3s16) -> Option<Machine> {
        read_in(self.client.session(), pos, machine)
    }

    /// Starts the machine at `pos` with its form's button, as a player does,
    /// and waits until the client sees it change: to running, or without
    /// power or at fault if it cannot run. If it is already running, without
    /// power or at fault, it is left as it is. [`ModError::NotAvailable`] if
    /// the client has no machine with a start/stop button there.
    pub async fn start(&mut self, pos: V3s16) -> Result<Machine, ClientError> {
        let current = self.with_button(pos)?;
        let before = current.state;
        if matches!(
            before,
            Some(MachineState::Running | MachineState::NoPower | MachineState::Fault)
        ) {
            return Ok(current);
        }
        self.press(pos, STATE_BUTTON).await?;
        self.wait_for(pos, |m| m.state != before).await
    }

    /// Stops the machine at `pos` with its form's button, and waits until
    /// the client sees it stopped. If it is stopped, standing by or blocked,
    /// it is left as it is. [`ModError::NotAvailable`] as for
    /// [`start`](Self::start).
    pub async fn stop(&mut self, pos: V3s16) -> Result<Machine, ClientError> {
        let current = self.with_button(pos)?;
        if matches!(
            current.state,
            Some(MachineState::Stopped | MachineState::Standby | MachineState::Blocked)
        ) {
            return Ok(current);
        }
        self.press(pos, STATE_BUTTON).await?;
        self.wait_for(pos, |m| m.state == Some(MachineState::Stopped))
            .await
    }

    /// Puts up to `count` items from slot `from` of the player's main list
    /// into `list` of the machine at `pos` (such as `src`), in its first slot
    /// that is empty or holds the same item, as a player does: the machine
    /// must be in reach. Waits until the client sees them there. The machine
    /// may take fewer, as it allows. [`ModError::NotAvailable`] if the
    /// client has no machine there; [`ModError::NoItem`] if slot `from` is
    /// empty, or the machine has no such list; [`ModError::NotEmpty`] if no
    /// slot of the list has room for the item; [`ModError::NoAnswer`] if the
    /// machine takes none.
    pub async fn put_in(
        &mut self,
        pos: V3s16,
        list: &str,
        from: u32,
        count: u16,
    ) -> Result<Machine, ClientError> {
        self.known(pos)?;
        self.move_in(pos, list, from, count).await?;
        self.known(pos)
    }

    /// Takes everything out of `list` of the machine at `pos` (such as
    /// `dst`) into the player's main list, as far as there is room, and waits
    /// until the client sees each slot it took from change.
    /// [`ModError::NotAvailable`] if the client has no machine there;
    /// [`ModError::NoItem`] if it has no such list.
    pub async fn take_out(&mut self, pos: V3s16, list: &str) -> Result<Machine, ClientError> {
        self.known(pos)?;
        self.move_out(pos, list).await?;
        self.known(pos)
    }

    /// The slots of `list` of the node at `pos`, as the client sees them.
    fn node_list(&self, pos: V3s16, list: &str) -> Option<Vec<Slot>> {
        let metadata = self.client.session().world().metadata(pos)?;
        metadata.inventory.list(list)?;
        Some(stacks(metadata, list))
    }

    /// [`put_in`](Self::put_in) for any node with an inventory.
    async fn move_in(
        &mut self,
        pos: V3s16,
        list: &str,
        from: u32,
        count: u16,
    ) -> Result<(), ClientError> {
        self.move_in_to(pos, list, from, None, count).await
    }

    /// [`move_in`](Self::move_in) into slot `at` of the list, or its first
    /// slot that will do if `at` is `None`.
    async fn move_in_to(
        &mut self,
        pos: V3s16,
        list: &str,
        from: u32,
        at: Option<usize>,
        count: u16,
    ) -> Result<(), ClientError> {
        let slots = self.node_list(pos, list).ok_or(ModError::NoItem)?;
        let stack = self.main_stack(from)?;
        let to = match at {
            Some(i) if i < slots.len() => i,
            Some(_) => return Err(ModError::NoItem.into()),
            None => slots
                .iter()
                .position(|s| s.as_ref().is_none_or(|(name, _)| *name == stack.name))
                .ok_or(ModError::NotEmpty)?,
        };
        let before = slots[to].clone();
        let action = InventoryAction::Move {
            count: count.min(stack.count),
            from: InventoryLocation::CurrentPlayer,
            from_list: "main".to_string(),
            from_index: from,
            to: InventoryLocation::NodeMeta(pos),
            to_list: list.to_string(),
            to_index: u32::try_from(to).unwrap_or(0),
        };
        self.client.inventory_action(action).await?;
        // the node's lists come after the player's
        let list = list.to_string();
        self.client
            .wait_until(ReplyTiming::default().limit, |s| {
                node_slot(s, pos, &list, to) != before
            })
            .await
    }

    /// [`take_out`](Self::take_out) for any node with an inventory.
    async fn move_out(&mut self, pos: V3s16, list: &str) -> Result<(), ClientError> {
        let slots = self.node_list(pos, list).ok_or(ModError::NoItem)?;
        for (index, stack) in slots.iter().enumerate() {
            let Some((_, count)) = stack else { continue };
            let action = InventoryAction::MoveSomewhere {
                count: *count,
                from: InventoryLocation::NodeMeta(pos),
                from_list: list.to_string(),
                from_index: u32::try_from(index).unwrap_or(0),
                to: InventoryLocation::CurrentPlayer,
                to_list: "main".to_string(),
            };
            self.client.inventory_action(action).await?;
        }
        // each slot taken from changes, though the node may fill it again
        let list = list.to_string();
        self.client
            .wait_until(ReplyTiming::default().limit, |s| {
                slots
                    .iter()
                    .enumerate()
                    .all(|(i, before)| before.is_none() || node_slot(s, pos, &list, i) != *before)
            })
            .await
    }

    /// The machine at `pos`. [`ModError::NotAvailable`] if the client has
    /// none there.
    fn known(&self, pos: V3s16) -> Result<Machine, ClientError> {
        self.machine(pos)
            .ok_or_else(|| ModError::NotAvailable.into())
    }

    /// The stack in slot `from` of the player's main list.
    /// [`ModError::NoItem`] if it is empty.
    fn main_stack(&self, from: u32) -> Result<ItemStack, ClientError> {
        self.client
            .session()
            .inventory()
            .item("main", from as usize)
            .filter(|s| !s.is_empty())
            .cloned()
            .ok_or_else(|| ModError::NoItem.into())
    }

    /// The machine at `pos`, which has a start/stop button.
    /// [`ModError::NotAvailable`] if the client has none there.
    fn with_button(&self, pos: V3s16) -> Result<Machine, ClientError> {
        let machine = self.known(pos)?;
        if machine.state.is_none() {
            return Err(ModError::NotAvailable.into());
        }
        Ok(machine)
    }

    /// Presses `button` in the form of the node at `pos`.
    /// [`ModError::NotAvailable`] if the client has no form for it, or the
    /// form has no such button.
    async fn press(&mut self, pos: V3s16, button: &str) -> Result<(), ClientError> {
        let mut form = self
            .client
            .session()
            .node_formspec(pos)
            .ok_or(ModError::NotAvailable)?;
        let answer = form.press(button).ok_or(ModError::NotAvailable)?;
        self.client.send_node_fields(pos, NODE_FORM, &answer).await
    }

    /// Waits until the machine at `pos` is as `done` says, as the client
    /// sees it, at most [`ReplyTiming::limit`].
    async fn wait_for(
        &mut self,
        pos: V3s16,
        done: impl Fn(&Machine) -> bool,
    ) -> Result<Machine, ClientError> {
        self.wait_for_machine(pos, ReplyTiming::default().limit, done)
            .await
    }

    /// Waits until the machine at `pos` is as `done` says, as the client
    /// sees it, at most `limit`. [`ModError::NoAnswer`] if it is not by
    /// then.
    pub async fn wait_for_machine(
        &mut self,
        pos: V3s16,
        limit: std::time::Duration,
        done: impl Fn(&Machine) -> bool,
    ) -> Result<Machine, ClientError> {
        self.client
            .wait_until(limit, |s| {
                read_in(s, pos, machine).is_some_and(|m| done(&m))
            })
            .await?;
        self.known(pos)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferris_luanti_proto::inventory::{InventoryList, ItemStack};

    const POS: V3s16 = V3s16 { x: 1, y: 2, z: 3 };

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
    fn a_generators_power_is_read_from_its_form() {
        let form = "size[5,4]label[0.2,-0.1;Flywheel]container[0,0.8]box[0,0;2.3,3.3;#395c74]            label[0.2,0;Power]label[0.7,0.4;25 ku]image[0,0.5;1,3;bar.png]            label[0.7,2.1;12 ku]container_end[]            image_button[3.2,2.0;1,1;techage_inv_button_on.png;state_button;]";
        let read = machine(
            POS,
            "techage:flywheel_on",
            &metadata(&[("formspec", form), ("infotext", "TA2 Flywheel -: running")]),
        )
        .unwrap();
        assert_eq!(
            read.power,
            Some(Power {
                current: 12,
                max: 25
            })
        );
        assert_eq!(read.state, Some(MachineState::Running));
    }

    fn form(button: &str) -> String {
        format!(
            "size[8,8]list[context;src;0,0;3,3;]\
             image_button[3.5,2;1,1;{button};state_button;]\
             list[context;dst;5,0;3,3;]"
        )
    }

    #[test]
    fn a_ta2_machines_infotext_and_form_give_its_state() {
        let mut meta = metadata(&[
            ("infotext", "TA2 Grinder -: no power"),
            ("formspec", &form("techage_inv_button_nopower.png")),
        ]);
        meta.inventory.set_list(InventoryList {
            name: "src".to_string(),
            width: 0,
            items: vec![ItemStack::new("default:cobble", 4), ItemStack::empty()],
        });
        meta.inventory.set_list(InventoryList {
            name: "dst".to_string(),
            width: 0,
            items: vec![ItemStack::empty()],
        });
        let read = machine(POS, "techage:ta2_grinder_pas", &meta).unwrap();
        assert_eq!(
            read,
            Machine {
                pos: POS,
                node: "techage:ta2_grinder_pas".to_string(),
                age: Some(2),
                number: None,
                status: "no power".to_string(),
                state: Some(MachineState::NoPower),
                lists: vec![
                    (
                        "src".to_string(),
                        vec![Some(("default:cobble".to_string(), 4)), None]
                    ),
                    ("dst".to_string(), vec![None]),
                ],
                power: None,
            }
        );
        assert_eq!(read.list("dst"), Some(&[None][..]));
    }

    #[test]
    fn a_ta3_machine_has_a_number_and_each_button_image_a_state() {
        for (image, state) in [
            ("techage_inv_button_on.png", MachineState::Running),
            ("techage_inv_button_warning.png", MachineState::Blocked),
            ("techage_inv_button_standby.png", MachineState::Standby),
            ("techage_inv_button_nopower.png", MachineState::NoPower),
            ("techage_inv_button_error.png", MachineState::Fault),
            ("techage_inv_button_off.png", MachineState::Stopped),
        ] {
            let meta = metadata(&[
                ("infotext", "TA3 Gravel Sieve 1234: no gravel"),
                ("formspec", &form(image)),
            ]);
            let read = machine(POS, "techage:ta3_gravelsieve_act", &meta).unwrap();
            assert_eq!(read.state, Some(state), "{image}");
            assert_eq!(read.number.as_deref(), Some("1234"));
            assert_eq!(read.status, "no gravel");
            assert_eq!(read.age, Some(3));
        }
        // not techage's, or nothing to read
        let meta = metadata(&[("infotext", "Chest")]);
        assert_eq!(machine(POS, "techage:ta3_grinder_pas", &meta), None);
        let meta = metadata(&[("infotext", "TA3 Grinder 12: running")]);
        assert_eq!(machine(POS, "default:furnace", &meta), None);
    }
}
