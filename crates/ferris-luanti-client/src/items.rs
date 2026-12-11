//! The items on the pointer: what clicking, dragging and the wheel do with
//! the slots of a form, as in Luanti (`GUIFormSpecMenu::OnEvent`). The server
//! does the moving; only what is on the pointer is kept here.

use std::time::Duration;

use ferris_luanti::proto::inventory::{InventoryAction, InventoryLocation, ItemStack};

/// How soon a second click is a double click.
const DOUBLE: Duration = Duration::from_millis(400);

/// The list crafting is done from, and what shows and gets its result.
const CRAFT: &str = "craft";
const PREVIEW: &str = "craftpreview";
const RESULT: &str = "craftresult";

/// A slot of a list of an inventory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Spot {
    pub(crate) location: InventoryLocation,
    pub(crate) list: String,
    pub(crate) index: u32,
}

/// What the inventories hold.
pub(crate) trait Stacks {
    /// What is in a slot; empty if there is no such slot.
    fn stack(&self, spot: &Spot) -> ItemStack;
    /// How many slots a list has.
    fn len(&self, location: &InventoryLocation, list: &str) -> u32;
    /// The most of an item in one slot.
    fn most(&self, stack: &ItemStack) -> u16;
}

/// The lists of a form that shift-clicks send items round.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Ring(pub(crate) Vec<(InventoryLocation, String)>);

impl Ring {
    fn after(
        &self,
        location: &InventoryLocation,
        list: &str,
    ) -> Option<&(InventoryLocation, String)> {
        if self.0.len() < 2 {
            return None;
        }
        let at = self
            .0
            .iter()
            .position(|(l, n)| l == location && n == list)?;
        self.0.get((at + 1) % self.0.len())
    }
}

/// A mouse button, or a notch of the wheel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Button {
    Left,
    Right,
    Middle,
    WheelUp,
    WheelDown,
}

/// What the pointer is on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Over {
    Slot(Spot),
    /// The form, but no slot.
    Window,
    /// Beside the form.
    Outside,
}

/// Items on the pointer: so many of what is in a slot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Held {
    pub(crate) spot: Spot,
    pub(crate) amount: u16,
}

/// A left drag that shares items between the slots it goes over.
#[derive(Debug)]
struct Spread {
    amount: u16,
    over: Vec<Spot>,
}

#[derive(Debug, Default)]
pub(crate) struct Hand {
    pub(crate) held: Option<Held>,
    pressed: Option<Button>,
    /// What was picked up is still being dragged.
    dragging: bool,
    spread: Option<Spread>,
    /// The result of a craft is to be sent on, not picked up.
    send_crafted: bool,
    /// The last left click on a slot, and when.
    clicked: Option<(Duration, Spot)>,
}

fn together(a: &ItemStack, b: &ItemStack) -> bool {
    a.name == b.name && a.wear == b.wear && a.metadata == b.metadata
}

fn moved(count: u16, from: &Spot, to: &Spot) -> InventoryAction {
    InventoryAction::Move {
        count,
        from: from.location.clone(),
        from_list: from.list.clone(),
        from_index: from.index,
        to: to.location.clone(),
        to_list: to.list.clone(),
        to_index: to.index,
    }
}

fn sent(count: u16, from: &Spot, to: &(InventoryLocation, String)) -> InventoryAction {
    InventoryAction::MoveSomewhere {
        count,
        from: from.location.clone(),
        from_list: from.list.clone(),
        from_index: from.index,
        to: to.0.clone(),
        to_list: to.1.clone(),
    }
}

impl Hand {
    /// A button goes down, or the wheel turns a notch.
    pub(crate) fn press(
        &mut self,
        button: Button,
        shift: bool,
        over: &Over,
        now: Duration,
        stacks: &impl Stacks,
        ring: &Ring,
    ) -> Vec<InventoryAction> {
        let mut actions = Vec::new();
        let wheel = matches!(button, Button::WheelUp | Button::WheelDown);
        if !wheel {
            if self.pressed.is_some() {
                return actions;
            }
            self.pressed = Some(button);
        }
        let spot = match over {
            Over::Slot(spot) => spot,
            Over::Window => return actions,
            Over::Outside => {
                let all = self.held.as_ref().map_or(0, |h| h.amount);
                let amount = match button {
                    Button::Left => all,
                    Button::Right | Button::WheelUp => 1,
                    Button::Middle => all.min(10),
                    Button::WheelDown => 0,
                };
                self.drop_some(amount, &mut actions);
                return actions;
            }
        };
        let double = button == Button::Left
            && self
                .clicked
                .take()
                .is_some_and(|(then, at)| at == *spot && now.saturating_sub(then) < DOUBLE);
        if button == Button::Left && !double {
            self.clicked = Some((now, spot.clone()));
        }
        let there = stacks.stack(spot);
        if spot.list == PREVIEW {
            let count = match button {
                Button::Middle => 10,
                Button::Left if shift => stacks.most(&there),
                _ => 1,
            };
            self.send_crafted = shift;
            actions.push(InventoryAction::Craft {
                count,
                craft_inv: spot.location.clone(),
            });
            return actions;
        }
        let Some(held) = self.held.clone() else {
            if button == Button::WheelUp || there.is_empty() {
                return actions;
            }
            let count = match button {
                Button::Left => there.count,
                Button::Right => there.count.div_ceil(2),
                Button::Middle => there.count.min(10),
                Button::WheelDown | Button::WheelUp => 1,
            };
            if shift {
                let count = if button == Button::Right { 1 } else { count };
                if let Some(to) = ring.after(&spot.location, &spot.list) {
                    actions.push(sent(count, spot, to));
                }
            } else {
                self.held = Some(Held {
                    spot: spot.clone(),
                    amount: count,
                });
                self.dragging = button != Button::WheelDown;
            }
            return actions;
        };
        let mine = stacks.stack(&held.spot);
        let same = *spot == held.spot;
        let matching = together(&mine, &there);
        let amount = match button {
            Button::Right | Button::WheelUp => 1,
            Button::Middle => held.amount.min(10),
            Button::Left => held.amount,
            Button::WheelDown => 0,
        };
        if shift && !same && matching {
            // everything like it goes on to the next list
            if let Some(to) = ring.after(&spot.location, &spot.list) {
                for index in 0..stacks.len(&spot.location, &spot.list) {
                    let from = Spot {
                        index,
                        ..spot.clone()
                    };
                    let stack = stacks.stack(&from);
                    if from != held.spot && !stack.is_empty() && together(&mine, &stack) {
                        actions.push(sent(stack.count, &from, to));
                    }
                }
            }
        } else if button == Button::Left && (there.is_empty() || matching) {
            if double {
                self.gather(spot, &mine, stacks, &mut actions);
            }
            // whether this is a click or the start of a spread is not yet
            // known
            if actions.is_empty() {
                self.spread = Some(Spread {
                    amount: held.amount,
                    over: vec![spot.clone()],
                });
            }
        } else if same {
            self.change(|n| match button {
                Button::WheelDown => n.saturating_add(1).min(there.count),
                _ => n.saturating_sub(amount),
            });
        } else if button == Button::WheelDown {
            self.pick_up(spot, 1, stacks, &mut actions);
        } else {
            self.put(spot, amount, stacks, &mut actions);
        }
        actions
    }

    /// A button comes up.
    pub(crate) fn release(
        &mut self,
        button: Button,
        over: &Over,
        stacks: &impl Stacks,
    ) -> Vec<InventoryAction> {
        let mut actions = Vec::new();
        if self.pressed.is_some_and(|pressed| pressed != button) {
            return actions;
        }
        self.pressed = None;
        if std::mem::take(&mut self.dragging)
            && let Some(held) = self.held.clone()
        {
            match over {
                Over::Slot(spot) if *spot != held.spot && spot.list != PREVIEW => {
                    let there = stacks.stack(spot);
                    if there.is_empty() || together(&stacks.stack(&held.spot), &there) {
                        self.put(spot, held.amount, stacks, &mut actions);
                    }
                }
                Over::Outside => self.drop_some(held.amount, &mut actions),
                _ => {}
            }
        }
        if button == Button::Left
            && let Some(spread) = self.spread.take()
            && let Some(held) = self.held.clone()
        {
            if spread.over.len() > 1 {
                let share = spread.amount / u16::try_from(spread.over.len()).unwrap_or(u16::MAX);
                let mine = stacks.stack(&held.spot);
                for spot in spread.over.iter().filter(|spot| **spot != held.spot) {
                    let room = stacks.most(&mine).saturating_sub(stacks.stack(spot).count);
                    let count = share.min(room);
                    if count > 0 {
                        actions.push(moved(count, &held.spot, spot));
                        self.change(|n| n.saturating_sub(count));
                    }
                }
                // what would go to its own slot stays there
                if spread.over.contains(&held.spot) {
                    let left = spread.amount % u16::try_from(spread.over.len()).unwrap_or(1);
                    self.change(|n| n.saturating_sub(share.saturating_add(left)));
                }
            } else if let Over::Slot(spot) = over {
                if *spot == held.spot {
                    // put back where it came from
                    self.held = None;
                } else {
                    self.put(spot, held.amount, stacks, &mut actions);
                }
            }
        }
        actions
    }

    /// The pointer comes onto another slot.
    pub(crate) fn enter(
        &mut self,
        spot: &Spot,
        shift: bool,
        stacks: &impl Stacks,
        ring: &Ring,
    ) -> Vec<InventoryAction> {
        let mut actions = Vec::new();
        let Some(button) = self.pressed else {
            return actions;
        };
        if spot.list == PREVIEW {
            return actions;
        }
        let there = stacks.stack(spot);
        let Some(held) = self.held.clone() else {
            if there.is_empty() {
                return actions;
            }
            if shift {
                let count = match button {
                    Button::Right => 1,
                    Button::Middle => there.count.min(10),
                    _ => there.count,
                };
                if let Some(to) = ring.after(&spot.location, &spot.list) {
                    actions.push(sent(count, spot, to));
                }
            } else if button == Button::Left {
                self.held = Some(Held {
                    spot: spot.clone(),
                    amount: there.count,
                });
                self.dragging = true;
            }
            return actions;
        };
        let same = *spot == held.spot;
        let matching = together(&stacks.stack(&held.spot), &there);
        let free = there.is_empty() || matching;
        if button != Button::Left {
            if !self.dragging && free {
                let amount = if button == Button::Middle {
                    held.amount.min(10)
                } else {
                    1
                };
                if same {
                    self.change(|n| n.saturating_sub(amount));
                } else {
                    self.put(spot, amount, stacks, &mut actions);
                }
            }
        } else if let Some(spread) = &mut self.spread
            && free
            && usize::from(spread.amount) > spread.over.len()
        {
            if !spread.over.contains(spot) {
                spread.over.push(spot.clone());
            }
        } else if self.dragging && matching && !same {
            self.pick_up(spot, there.count, stacks, &mut actions);
        }
        actions
    }

    /// Takes in what the inventories hold now: items gone from under the
    /// pointer, and the result of a craft, in the inventory `craft`.
    pub(crate) fn look(
        &mut self,
        craft: Option<&InventoryLocation>,
        stacks: &impl Stacks,
        ring: &Ring,
    ) -> Vec<InventoryAction> {
        let mut actions = Vec::new();
        if let Some(held) = &self.held
            && stacks.stack(&held.spot).is_empty()
        {
            self.held = None;
        }
        let Some(location) = craft else {
            return actions;
        };
        let result = Spot {
            location: location.clone(),
            list: RESULT.into(),
            index: 0,
        };
        let crafted = stacks.stack(&result);
        if !crafted.is_empty() {
            if self.send_crafted {
                self.send_crafted = false;
                if let Some(to) = ring.after(location, CRAFT) {
                    actions.push(sent(crafted.count, &result, to));
                }
            } else if self.held.as_ref().is_none_or(|h| h.spot == result) {
                self.held = Some(Held {
                    spot: result,
                    amount: crafted.count,
                });
                self.dragging = false;
            }
        }
        actions
    }

    /// Lets go of everything, as when the form closes. The items stay where
    /// they are.
    pub(crate) fn clear(&mut self) {
        *self = Self::default();
    }

    fn change(&mut self, to: impl FnOnce(u16) -> u16) {
        if let Some(held) = &mut self.held {
            held.amount = to(held.amount);
            if held.amount == 0 {
                self.held = None;
                self.dragging = false;
            }
        }
    }

    fn drop_some(&mut self, amount: u16, actions: &mut Vec<InventoryAction>) {
        let Some(held) = &self.held else {
            return;
        };
        let count = amount.min(held.amount);
        if count > 0 {
            actions.push(InventoryAction::Drop {
                count,
                from: held.spot.location.clone(),
                from_list: held.spot.list.clone(),
                from_index: held.spot.index,
            });
            self.change(|n| n.saturating_sub(count));
        }
    }

    /// Puts items from the pointer in a slot. A different item there changes
    /// places with them.
    fn put(
        &mut self,
        spot: &Spot,
        amount: u16,
        stacks: &impl Stacks,
        actions: &mut Vec<InventoryAction>,
    ) {
        let Some(held) = self.held.clone() else {
            return;
        };
        let mine = stacks.stack(&held.spot);
        let there = stacks.stack(spot);
        let count = amount.min(held.amount);
        if count == 0 {
            return;
        }
        if there.is_empty() || together(&mine, &there) {
            let count = count.min(stacks.most(&mine).saturating_sub(there.count));
            if count > 0 {
                actions.push(moved(count, &held.spot, spot));
                self.change(|n| n.saturating_sub(count));
            }
        } else {
            actions.push(moved(count, &held.spot, spot));
            // what was there is now under the pointer
            self.dragging = false;
            if let Some(held) = &mut self.held {
                held.amount = there.count;
            }
        }
    }

    /// Takes items like the ones on the pointer from another slot.
    fn pick_up(
        &mut self,
        spot: &Spot,
        amount: u16,
        stacks: &impl Stacks,
        actions: &mut Vec<InventoryAction>,
    ) {
        let Some(held) = &mut self.held else {
            return;
        };
        let mine = stacks.stack(&held.spot);
        let there = stacks.stack(spot);
        if there.is_empty() || !together(&mine, &there) {
            return;
        }
        let count = amount
            .min(there.count)
            .min(stacks.most(&mine).saturating_sub(held.amount));
        if count > 0 {
            actions.push(moved(count, spot, &held.spot));
            held.amount = held.amount.saturating_add(count);
        }
    }

    /// A double click: everything like what is on the pointer, in the list
    /// clicked, comes to the slot clicked, as much as it holds.
    fn gather(
        &mut self,
        into: &Spot,
        mine: &ItemStack,
        stacks: &impl Stacks,
        actions: &mut Vec<InventoryAction>,
    ) {
        let mut room = stacks.most(mine).saturating_sub(stacks.stack(into).count);
        for index in 0..stacks.len(&into.location, &into.list) {
            let from = Spot {
                index,
                ..into.clone()
            };
            let stack = stacks.stack(&from);
            if from == *into || stack.is_empty() || !together(mine, &stack) {
                continue;
            }
            let count = stack.count.min(room);
            if count == 0 {
                break;
            }
            room -= count;
            actions.push(moved(count, &from, into));
            if let Some(held) = &mut self.held {
                held.amount = held.amount.saturating_add(count);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    const ME: InventoryLocation = InventoryLocation::CurrentPlayer;

    struct Bags(HashMap<(String, u32), ItemStack>);

    impl Stacks for Bags {
        fn stack(&self, spot: &Spot) -> ItemStack {
            self.0
                .get(&(spot.list.clone(), spot.index))
                .cloned()
                .unwrap_or_else(ItemStack::empty)
        }
        fn len(&self, _: &InventoryLocation, _: &str) -> u32 {
            8
        }
        fn most(&self, _: &ItemStack) -> u16 {
            99
        }
    }

    fn items(name: &str, count: u16) -> ItemStack {
        let mut stack = ItemStack::empty();
        stack.name = name.into();
        stack.count = count;
        stack
    }

    /// 20 dirt, 4 stone, 10 dirt in the first three slots of `main`.
    fn bags() -> Bags {
        let slots = [items("dirt", 20), items("stone", 4), items("dirt", 10)];
        Bags(
            (0u32..)
                .zip(slots)
                .map(|(i, stack)| (("main".to_string(), i), stack))
                .collect(),
        )
    }

    fn spot(list: &str, index: u32) -> Spot {
        Spot {
            location: ME,
            list: list.into(),
            index,
        }
    }

    fn at(index: u32) -> Over {
        Over::Slot(spot("main", index))
    }

    fn ring() -> Ring {
        Ring(vec![(ME, "main".into()), (ME, "craft".into())])
    }

    fn holding(hand: &Hand) -> Option<(u32, u16)> {
        hand.held.as_ref().map(|h| (h.spot.index, h.amount))
    }

    fn secs(s: u64) -> Duration {
        Duration::from_secs(s)
    }

    /// A click and its release in one place.
    fn click(hand: &mut Hand, button: Button, over: &Over, when: u64) -> Vec<InventoryAction> {
        let bags = bags();
        let mut actions = hand.press(button, false, over, secs(when), &bags, &ring());
        actions.extend(hand.release(button, over, &bags));
        actions
    }

    fn move_to(count: u16, from: u32, to: u32) -> InventoryAction {
        moved(count, &spot("main", from), &spot("main", to))
    }

    #[test]
    fn a_click_picks_up_and_another_puts_down() {
        let mut hand = Hand::default();
        assert!(click(&mut hand, Button::Left, &at(0), 0).is_empty());
        assert_eq!(holding(&hand), Some((0, 20)));
        assert_eq!(
            click(&mut hand, Button::Left, &at(5), 1),
            [move_to(20, 0, 5)]
        );
        assert_eq!(holding(&hand), None);
    }

    #[test]
    fn right_takes_half_and_puts_one_middle_moves_ten() {
        let mut hand = Hand::default();
        click(&mut hand, Button::Right, &at(0), 0);
        assert_eq!(holding(&hand), Some((0, 10)));
        assert_eq!(
            click(&mut hand, Button::Right, &at(5), 1),
            [move_to(1, 0, 5)]
        );
        assert_eq!(holding(&hand), Some((0, 9)));
        assert_eq!(
            click(&mut hand, Button::Middle, &at(6), 2),
            [move_to(9, 0, 6)]
        );
        assert_eq!(holding(&hand), None);
    }

    #[test]
    fn dragging_to_a_slot_moves_there() {
        let (mut hand, bags) = (Hand::default(), bags());
        hand.press(Button::Left, false, &at(0), secs(0), &bags, &ring());
        let actions = hand.release(Button::Left, &at(5), &bags);
        assert_eq!(actions, [move_to(20, 0, 5)]);
    }

    #[test]
    fn a_click_on_another_item_changes_places_with_it() {
        let mut hand = Hand::default();
        click(&mut hand, Button::Left, &at(0), 0);
        assert_eq!(
            click(&mut hand, Button::Left, &at(1), 1),
            [move_to(20, 0, 1)]
        );
        assert_eq!(holding(&hand), Some((0, 4)));
    }

    #[test]
    fn a_click_beside_the_form_drops() {
        let mut hand = Hand::default();
        click(&mut hand, Button::Left, &at(0), 0);
        assert!(click(&mut hand, Button::Left, &Over::Window, 1).is_empty());
        let dropped = |count| InventoryAction::Drop {
            count,
            from: ME,
            from_list: "main".into(),
            from_index: 0,
        };
        assert_eq!(
            click(&mut hand, Button::Right, &Over::Outside, 2),
            [dropped(1)]
        );
        assert_eq!(
            click(&mut hand, Button::Left, &Over::Outside, 3),
            [dropped(19)]
        );
        assert_eq!(holding(&hand), None);
    }

    #[test]
    fn a_shift_click_sends_to_the_next_list() {
        let (mut hand, bags) = (Hand::default(), bags());
        let actions = hand.press(Button::Left, true, &at(0), secs(0), &bags, &ring());
        let to = (ME, "craft".to_string());
        assert_eq!(actions, [sent(20, &spot("main", 0), &to)]);
        assert_eq!(holding(&hand), None);
    }

    #[test]
    fn a_left_drag_shares_between_the_slots_gone_over() {
        let (mut hand, bags) = (Hand::default(), bags());
        click(&mut hand, Button::Left, &at(0), 0);
        hand.press(Button::Left, false, &at(5), secs(1), &bags, &ring());
        for index in [6, 7, 6] {
            hand.enter(&spot("main", index), false, &bags, &ring());
        }
        let actions = hand.release(Button::Left, &at(7), &bags);
        assert_eq!(
            actions,
            [move_to(6, 0, 5), move_to(6, 0, 6), move_to(6, 0, 7)]
        );
        // what does not share out stays on the pointer
        assert_eq!(holding(&hand), Some((0, 2)));
    }

    #[test]
    fn a_right_drag_leaves_one_in_each_slot() {
        let (mut hand, bags) = (Hand::default(), bags());
        click(&mut hand, Button::Left, &at(0), 0);
        let mut actions = hand.press(Button::Right, false, &at(5), secs(1), &bags, &ring());
        actions.extend(hand.enter(&spot("main", 6), false, &bags, &ring()));
        assert_eq!(actions, [move_to(1, 0, 5), move_to(1, 0, 6)]);
    }

    #[test]
    fn a_double_click_gathers_all_of_a_kind() {
        let mut hand = Hand::default();
        click(&mut hand, Button::Left, &at(0), 0);
        let actions = click(&mut hand, Button::Left, &at(0), 0);
        assert_eq!(actions, [move_to(10, 2, 0)]);
        assert_eq!(holding(&hand), Some((0, 30)));
    }

    #[test]
    fn the_wheel_moves_one_at_a_time() {
        let mut hand = Hand::default();
        let bags = bags();
        let wheel = |hand: &mut Hand, button, index| {
            hand.press(button, false, &at(index), secs(0), &bags, &ring())
        };
        assert!(wheel(&mut hand, Button::WheelDown, 0).is_empty());
        assert_eq!(holding(&hand), Some((0, 1)));
        assert_eq!(wheel(&mut hand, Button::WheelDown, 2), [move_to(1, 2, 0)]);
        assert_eq!(wheel(&mut hand, Button::WheelUp, 5), [move_to(1, 0, 5)]);
        assert_eq!(holding(&hand), Some((0, 1)));
    }

    #[test]
    fn what_is_crafted_comes_to_the_pointer_or_goes_on() {
        let (mut hand, mut bags) = (Hand::default(), bags());
        let preview = Over::Slot(spot(PREVIEW, 0));
        let craft = |count| InventoryAction::Craft {
            count,
            craft_inv: ME,
        };
        assert_eq!(click(&mut hand, Button::Left, &preview, 0), [craft(1)]);
        bags.0.insert((RESULT.into(), 0), items("stick", 4));
        assert!(hand.look(Some(&ME), &bags, &ring()).is_empty());
        assert_eq!(
            hand.held,
            Some(Held {
                spot: spot(RESULT, 0),
                amount: 4
            })
        );
        // with shift it goes on from the crafting grid's place in the ring
        hand.clear();
        hand.press(Button::Middle, true, &preview, secs(1), &bags, &ring());
        let actions = hand.look(Some(&ME), &bags, &ring());
        let to = (ME, "main".to_string());
        assert_eq!(actions, [sent(4, &spot(RESULT, 0), &to)]);
        assert_eq!(hand.held, None);
    }

    #[test]
    fn items_gone_from_their_slot_leave_the_pointer() {
        let (mut hand, mut bags) = (Hand::default(), bags());
        click(&mut hand, Button::Left, &at(0), 0);
        bags.0.remove(&("main".to_string(), 0));
        hand.look(None, &bags, &ring());
        assert_eq!(hand.held, None);
    }
}
