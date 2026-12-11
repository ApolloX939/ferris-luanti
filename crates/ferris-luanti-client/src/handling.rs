//! The one in control working the forms in the window: items are moved with
//! the mouse as in Luanti, and I opens the inventory.

use eframe::egui::{self, Key, PointerButton, Pos2, Rect};
use ferris_luanti::proto::formspec::{Form, Submission};
use ferris_luanti::proto::inventory::{InventoryLocation, ItemStack};
use ferris_luanti::proto::text::unescape_enriched;
use ferris_luanti::session::{NoLogin, Session};
use ferris_luanti::viewer::link::{Answered, Control, Menu, ToBot};
use ferris_luanti_render::form::{Control as Part, ControlKind};

use crate::edits::{Edit, Edits};
use crate::items::{Button, Over, Ring, Spot, Stacks};
use crate::keys::Action;
use crate::{FormPicture, Tab, Viewer};

/// Which of the forms in the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Which {
    /// The one over the view.
    Popup,
    /// The inventory screen in its tab.
    Side,
}

/// The most characters a field takes in the window, which keeps an answer
/// well within what a viewer may send.
const MOST_TYPED: usize = 8000;

/// How far a notch of the wheel moves a scrollbar.
const NOTCH: i32 = 10;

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
        self.forget_old_edits();
        // Esc closes a form even while one of its fields is written in
        let i = !ctx.egui_wants_keyboard_input()
            && ui.input(|i| i.key_pressed(self.keys.of(Action::Inventory)));
        // unless it is only putting away a list of choices
        let escape = !egui::Popup::is_any_open(&ctx) && ui.input(|i| i.key_pressed(Key::Escape));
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
        let fields = match &self.popup {
            Some(shown) => Form::new(self.popup_edits.applied(&shown.spec)).close(),
            // not drawn yet, so there is only closing to say
            None => Submission {
                fields: [("quit".to_string(), "true".to_string())].into(),
            },
        };
        self.answer(Which::Popup, fields);
    }

    /// Edits are for the form they were made in.
    fn forget_old_edits(&mut self) {
        if self.edited_popup != self.menu {
            self.edited_popup.clone_from(&self.menu);
            self.popup_edits = Edits::default();
        }
        let text = self
            .copy
            .as_ref()
            .and_then(|copy| copy.session().inventory_formspec())
            .unwrap_or_default();
        if self.edited_side != text {
            self.edited_side = text.to_string();
            self.side_edits = Edits::default();
        }
    }

    /// Sends the answer of a form, and puts it away if that closes it.
    fn answer(&mut self, which: Which, fields: Submission) {
        let form = match (which, &self.menu) {
            (Which::Side, _) => Answered::Server(String::new()),
            (Which::Popup, Some(Menu::Server { formname, .. })) => {
                Answered::Server(formname.clone())
            }
            (Which::Popup, Some(Menu::Node { position })) => Answered::Node(*position),
            (Which::Popup, None) => return,
        };
        let quits = fields.quits();
        self.ask(ToBot::Answer { form, fields });
        if quits {
            self.hand.clear();
            match which {
                Which::Popup => self.close_form(),
                // closing the inventory screen goes back to steering
                Which::Side => {
                    if std::mem::take(&mut self.to_inventory) {
                        self.recapture = true;
                    }
                }
            }
        }
    }

    /// Lays what takes input over a form's picture in `area`, for the one in
    /// control.
    pub(crate) fn work_controls(&mut self, ui: &mut egui::Ui, which: Which, area: Rect) {
        if self.watched.control != Control::Yours || self.pilot.look.is_some() {
            return;
        }
        let shown = match which {
            Which::Popup => &self.popup,
            // the other tabs show nothing to be answered
            Which::Side if self.tab == Tab::Inventory => &self.side_picture,
            Which::Side => return,
        };
        let Some(shown) = shown else {
            return;
        };
        let (parts, spec) = (shown.controls.clone(), shown.spec.clone());
        let mut edits = match which {
            Which::Popup => std::mem::take(&mut self.popup_edits),
            Which::Side => std::mem::take(&mut self.side_edits),
        };
        let scale = ui.ctx().pixels_per_point();
        let mut answers = Vec::new();
        for (number, part) in parts.iter().enumerate() {
            let [left, top, right, bottom] = part.area.map(|side| side as f32 / scale);
            let at = Rect::from_min_max(egui::pos2(left, top), egui::pos2(right, bottom))
                .translate(area.min.to_vec2());
            let id = egui::Id::new(("part", which == Which::Popup, number, &part.name));
            let form = || Form::new(edits.applied(&spec));
            if let Some((edit, answer)) = work(ui, id, at, part, &edits, &form) {
                match edit {
                    Some(Change::Value(edit)) => {
                        edits.values.insert(part.name.clone(), edit);
                    }
                    Some(Change::Rows(first)) => {
                        edits.rows.insert(part.name.clone(), first);
                    }
                    None => {}
                }
                answers.extend(answer);
            }
        }
        match which {
            Which::Popup => self.popup_edits = edits,
            Which::Side => self.side_edits = edits,
        }
        for answer in answers {
            self.answer(which, answer);
        }
    }

    fn handle_items(&mut self, ui: &mut egui::Ui) {
        // with no form to hold them there is nothing on the pointer
        if self.popup.is_none() && self.side_area.is_none() {
            self.hand.clear();
            return;
        }
        // what is clicked in an open list of choices is not on the slots under it
        if egui::Popup::is_any_open(ui.ctx()) {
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

/// What working a part of a form changes in it.
enum Change {
    Value(Edit),
    Rows(usize),
}

/// A part of a form worked this frame: what that changes, and what the
/// server is told of it.
type Worked = Option<(Option<Change>, Option<Submission>)>;

/// The notches the wheel has turned over `at`, away from oneself counting up,
/// which are then no one else's.
fn wheel(ui: &egui::Ui, at: Rect) -> i32 {
    if !ui.rect_contains_pointer(at) {
        return 0;
    }
    ui.input_mut(|input| {
        let mut notches = 0;
        input.events.retain(|event| match event {
            egui::Event::MouseWheel { delta, .. } if delta.y != 0.0 => {
                notches += if delta.y > 0.0 { 1 } else { -1 };
                false
            }
            _ => true,
        });
        if notches != 0 {
            input.smooth_scroll_delta = egui::Vec2::ZERO;
        }
        notches
    })
}

fn work(
    ui: &mut egui::Ui,
    id: egui::Id,
    at: Rect,
    part: &Part,
    edits: &Edits,
    form: &dyn Fn() -> Form,
) -> Worked {
    let name = part.name.as_str();
    let value = edits.values.get(name);
    let told = |response: egui::Response| {
        let enabled = ui.is_enabled();
        let label = name.to_string();
        response.widget_info(move || {
            egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, label.clone())
        });
        response
    };
    match &part.kind {
        ControlKind::Button => {
            let response = ui.interact(at, id, egui::Sense::click());
            told(response).clicked().then(|| (None, form().press(name)))
        }
        ControlKind::Checkbox { ticked } => {
            let ticked = match value {
                Some(Edit::Ticked(ticked)) => *ticked,
                _ => *ticked,
            };
            let response = ui.interact(at, id, egui::Sense::click());
            told(response).clicked().then(|| {
                let change = Change::Value(Edit::Ticked(!ticked));
                (Some(change), form().set_checked(name, !ticked))
            })
        }
        ControlKind::Tab { index } => {
            let response = ui.interact(at, id, egui::Sense::click());
            let response = told(response);
            response
                .clicked()
                .then(|| (None, form().select_tab(name, *index)))
        }
        ControlKind::Row { index } => {
            let response = ui.interact(at, id, egui::Sense::click());
            let double = response.double_clicked();
            (response.clicked() || double).then(|| {
                let change = Change::Value(Edit::Chosen(*index));
                (Some(change), form().select_row(name, *index, double))
            })
        }
        ControlKind::Rows { first, most } => {
            let turned = wheel(ui, at);
            let from = edits.rows.get(name).copied().unwrap_or(*first);
            let steps = usize::try_from(turned.unsigned_abs()).unwrap_or(0);
            let to = if turned > 0 {
                from.saturating_sub(steps)
            } else {
                from.saturating_add(steps).min(*most)
            };
            (to != from).then_some((Some(Change::Rows(to)), None))
        }
        ControlKind::Scrollbar {
            vertical,
            value: drawn,
            min,
            max,
        } => {
            let from = match value {
                Some(Edit::Scrolled(from)) => *from,
                _ => *drawn,
            };
            let response = ui.interact(at, id, egui::Sense::click_and_drag());
            let response = told(response);
            // down and right are further on
            let turned = wheel(ui, at);
            let mut to = from.saturating_sub(turned.saturating_mul(NOTCH));
            if (response.dragged() || response.clicked())
                && let Some(pointer) = response.interact_pointer_pos()
            {
                let part = if *vertical {
                    (pointer.y - at.top()) / at.height().max(1.0)
                } else {
                    (pointer.x - at.left()) / at.width().max(1.0)
                };
                let along = f64::from(part.clamp(0.0, 1.0)) * f64::from(max - min);
                to = min + along.round() as i32;
            }
            let to = to.clamp(*min, (*max).max(*min));
            (to != from).then(|| {
                let change = Change::Value(Edit::Scrolled(to));
                (Some(change), form().set_scroll(name, to))
            })
        }
        ControlKind::Dropdown { items, chosen } => {
            let chosen = match value {
                Some(Edit::Chosen(chosen)) => chosen.checked_sub(1),
                _ => *chosen,
            };
            let mut picked = None;
            let text = chosen.and_then(|i| items.get(i)).map_or("", String::as_str);
            ui.scope_builder(egui::UiBuilder::new().max_rect(at), |ui| {
                // as tall as the form has it, and not only as a line of text
                ui.spacing_mut().interact_size.y = at.height();
                egui::ComboBox::from_id_salt(id)
                    .width(at.width())
                    .selected_text(unescape_enriched(text))
                    .show_ui(ui, |ui| {
                        for (i, item) in items.iter().enumerate() {
                            let item = unescape_enriched(item);
                            if ui.selectable_label(chosen == Some(i), item).clicked() {
                                picked = Some(i + 1);
                            }
                        }
                    });
            });
            picked.map(|picked| {
                let change = Change::Value(Edit::Chosen(picked));
                (Some(change), form().select_item(name, picked))
            })
        }
        ControlKind::Field {
            multiline,
            password,
            text,
        } => {
            let mut text = match value {
                Some(Edit::Text(text)) => text.clone(),
                _ => text.clone(),
            };
            let field = if *multiline {
                egui::TextEdit::multiline(&mut text)
            } else {
                egui::TextEdit::singleline(&mut text).password(*password)
            };
            let response = ui.put(at, field.id(id).char_limit(MOST_TYPED));
            let enter =
                !*multiline && response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            let answer = enter.then(|| {
                let mut form = form();
                form.set_text(name, &text);
                form.enter(name)
            });
            (response.changed() || enter).then(|| {
                let change = Change::Value(Edit::Text(text));
                (Some(change), answer.flatten())
            })
        }
    }
}
