//! The one in control working the forms in the window: items are moved with
//! the mouse as in Luanti, and I opens the inventory.

use eframe::egui::{self, Key, PointerButton, Pos2, Rect};
use ferris_luanti::proto::inventory::{InventoryLocation, ItemStack};
use ferris_luanti::session::{NoLogin, Session};
use ferris_luanti::viewer::link::{Answered, Control, Menu, ToBot};

use crate::items::{Button, Over, Ring, Spot, Stacks};
use crate::{FormPicture, Tab, Viewer};

/// The list that shows what could be crafted.
const PREVIEW: &str = "craftpreview";

/// What is in the inventories of the copy of the bot's state.
struct Seen<'a>(&'a Session<NoLogin>);

impl Stacks for Seen<'_> {
    fn stack(&self, spot: &Spot) -> ItemStack {
        self.0
            .inventory_at(&spot.location)
            .and_then(|inventory| inventory.list(&spot.list))
            .and_then(|list| list.items.get(usize::try_from(spot.index).ok()?))
            .cloned()
            .unwrap_or_else(ItemStack::empty)
    }

    fn len(&self, location: &InventoryLocation, list: &str) -> u32 {
        self.0
            .inventory_at(location)
            .and_then(|inventory| inventory.list(list))
            .map_or(0, |list| u32::try_from(list.items.len()).unwrap_or(0))
    }

    fn most(&self, stack: &ItemStack) -> u16 {
        // an item there is no definition of stacks as items do by default
        self.0
            .item_defs()
            .and_then(|defs| defs.get(&stack.name).ok()?)
            .map_or(99, |d| u16::try_from(d.stack_max).unwrap_or(1).max(1))
    }
}

/// Where in a form's picture a point of the window is, in its pixels.
fn within(area: Rect, at: Pos2, scale: f32) -> (i32, i32) {
    let at = (at - area.min) * scale;
    (at.x.floor() as i32, at.y.floor() as i32)
}

/// What a form has at a point of the window that its picture covers.
fn on(form: &FormPicture, area: Rect, at: Pos2, scale: f32) -> Option<Over> {
    let (x, y) = within(area, at, scale);
    let inside = |[left, top, right, bottom]: [i32; 4]| {
        (left..right).contains(&x) && (top..bottom).contains(&y)
    };
    match form.spots.iter().rev().find(|(area, _)| inside(*area)) {
        Some((_, spot)) => Some(Over::Slot(spot.clone())),
        None => inside(form.window).then_some(Over::Window),
    }
}

impl Viewer {
    /// Whether a form is open over the view.
    pub(crate) fn form_open(&self) -> bool {
        self.menu.is_some() && !self.popup_hidden
    }

    /// What the pointer is on, and the lists a shift-click there sends round.
    fn over(&self, at: Pos2, scale: f32) -> Option<(Over, Ring)> {
        let forms = [
            (&self.popup, self.popup_area),
            (&self.side_picture, self.side_area),
        ];
        for (form, area) in forms {
            if let (Some(form), Some(area)) = (form, area)
                && let Some(over) = on(form, area, at, scale)
            {
                return Some((over, form.ring.clone()));
            }
        }
        // items are thrown into the world by clicking on it
        (self.hand.held.is_some() && self.view_area.contains(at))
            .then(|| (Over::Outside, Ring::default()))
    }

    /// Where a crafted item would be, for the forms there are.
    fn crafting(&self) -> Option<InventoryLocation> {
        [&self.popup, &self.side_picture]
            .into_iter()
            .flatten()
            .flat_map(|form| &form.spots)
            .find(|(_, spot)| spot.list == PREVIEW)
            .map(|(_, spot)| spot.location.clone())
    }

    /// Takes in what has changed under the pointer.
    pub(crate) fn look_at_held(&mut self) {
        if self.watched.control != Control::Yours {
            return;
        }
        let craft = self.crafting();
        let Some(copy) = &self.copy else {
            return;
        };
        let ring = [&self.popup, &self.side_picture]
            .into_iter()
            .flatten()
            .map(|form| &form.ring)
            .find(|ring| !ring.0.is_empty())
            .cloned()
            .unwrap_or_default();
        let actions = self.hand.look(craft.as_ref(), &Seen(copy.session()), &ring);
        for action in actions {
            self.ask(ToBot::Inventory(action));
        }
    }

    /// Takes in the mouse and the keys that work forms, as the window was
    /// last shown.
    pub(crate) fn handle_forms(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        self.handled = false;
        if self.watched.control != Control::Yours {
            self.hand.clear();
            self.to_inventory = false;
            self.form_took = false;
            return;
        }
        // a form takes the mouse while it is open, and gives it back
        if self.form_open() && self.pilot.look.is_some() {
            self.release(&ctx);
            self.form_took = true;
        } else if !self.form_open() && std::mem::take(&mut self.form_took) {
            self.capture(&ctx);
        }
        let typing = ctx.egui_wants_keyboard_input();
        let pressed = |key| !typing && ui.input(|i| i.key_pressed(key));
        let (i, escape) = (pressed(Key::I), pressed(Key::Escape));
        if self.pilot.look.is_some() {
            if i {
                self.release(&ctx);
                self.tab = Tab::Inventory;
                self.side_open = true;
                self.to_inventory = true;
                ui.input_mut(|input| input.events.clear());
            }
            return;
        }
        if self.form_open() && escape {
            self.shut_form();
            return;
        }
        if self.to_inventory && (i || escape) {
            self.to_inventory = false;
            self.hand.clear();
            self.capture(&ctx);
            ui.input_mut(|input| input.events.clear());
            return;
        }
        self.handle_items(ui);
    }

    /// Closes the form over the view, as Esc does.
    fn shut_form(&mut self) {
        let form = match &self.menu {
            Some(Menu::Server { formname, .. }) => Answered::Server(formname.clone()),
            Some(Menu::Node { position }) => Answered::Node(*position),
            None => return,
        };
        let mut fields = ferris_luanti::proto::formspec::Submission::default();
        fields.fields.insert("quit".into(), "true".into());
        self.ask(ToBot::Answer { form, fields });
        self.hand.clear();
        self.close_form();
    }

    fn handle_items(&mut self, ui: &mut egui::Ui) {
        // with no form to hold them there is nothing on the pointer
        if self.popup.is_none() && self.side_area.is_none() {
            self.hand.clear();
            return;
        }
        let scale = ui.ctx().pixels_per_point();
        let now = self.started.elapsed();
        let (events, pointer) = ui.input(|i| (i.events.clone(), i.pointer.hover_pos()));
        let mut actions = Vec::new();
        let mut wheeled = false;
        for event in events {
            let Some(copy) = &self.copy else {
                break;
            };
            let stacks = Seen(copy.session());
            match event {
                egui::Event::PointerButton {
                    pos,
                    button,
                    pressed,
                    modifiers,
                } => {
                    let button = match button {
                        PointerButton::Primary => Button::Left,
                        PointerButton::Secondary => Button::Right,
                        PointerButton::Middle => Button::Middle,
                        _ => continue,
                    };
                    let over = self.over(pos, scale);
                    self.handled |= over.is_some();
                    if pressed {
                        if let Some((over, ring)) = over {
                            self.entered = match &over {
                                Over::Slot(spot) => Some(spot.clone()),
                                _ => None,
                            };
                            let shift = modifiers.shift;
                            actions
                                .extend(self.hand.press(button, shift, &over, now, &stacks, &ring));
                        }
                    } else {
                        let over = over.map_or(Over::Window, |(over, _)| over);
                        actions.extend(self.hand.release(button, &over, &stacks));
                    }
                }
                egui::Event::PointerMoved(pos) => {
                    let over = self.over(pos, scale);
                    let Some((Over::Slot(spot), ring)) = over else {
                        self.entered = None;
                        continue;
                    };
                    if self.entered.as_ref() != Some(&spot) {
                        let shift = ui.input(|i| i.modifiers.shift);
                        actions.extend(self.hand.enter(&spot, shift, &stacks, &ring));
                        self.entered = Some(spot);
                    }
                }
                egui::Event::MouseWheel {
                    delta, modifiers, ..
                } if delta.y != 0.0 => {
                    let over = pointer.and_then(|at| self.over(at, scale));
                    let Some((over @ Over::Slot(_), ring)) = over else {
                        continue;
                    };
                    let button = if delta.y > 0.0 {
                        Button::WheelUp
                    } else {
                        Button::WheelDown
                    };
                    let shift = modifiers.shift;
                    actions.extend(self.hand.press(button, shift, &over, now, &stacks, &ring));
                    wheeled = true;
                }
                _ => {}
            }
        }
        // the wheel over a slot is not to scroll the form too
        if wheeled {
            ui.input_mut(|i| {
                i.events
                    .retain(|e| !matches!(e, egui::Event::MouseWheel { .. }));
                i.smooth_scroll_delta = egui::Vec2::ZERO;
            });
        }
        for action in actions {
            self.ask(ToBot::Inventory(action));
        }
    }

    /// Draws what is on the pointer at it.
    pub(crate) fn show_held(&self, ui: &egui::Ui) {
        let (Some(_), Some(picture), Some(at)) = (
            &self.hand.held,
            &self.held_picture,
            ui.input(|i| i.pointer.hover_pos()),
        ) else {
            return;
        };
        let size = picture.size_vec2() / ui.ctx().pixels_per_point();
        let layer = egui::LayerId::new(egui::Order::Tooltip, egui::Id::new("held items"));
        let whole = Rect::from_min_max(Pos2::ZERO, egui::pos2(1.0, 1.0));
        ui.ctx().layer_painter(layer).image(
            picture.id(),
            Rect::from_center_size(at, size),
            whole,
            egui::Color32::WHITE,
        );
    }
}
