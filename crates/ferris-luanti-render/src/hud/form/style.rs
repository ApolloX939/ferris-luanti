//! What `style[]` and `style_type[]` say of each element (`StyleSpec`).

use std::collections::{BTreeMap, HashMap};

use ferris_luanti_proto::formspec::Element;

/// The properties of one element, by name.
pub(super) type Style = BTreeMap<String, String>;

/// The style of every element that has a name, as the rules before it make it.
#[derive(Debug, Default)]
pub(super) struct Styles {
    by_type: HashMap<String, Style>,
    by_name: HashMap<String, Style>,
    /// By where the element is, as two may be alike.
    found: HashMap<*const Element, Style>,
}

impl Styles {
    pub(super) fn of(elements: &[Element]) -> Self {
        let mut styles = Self::default();
        styles.walk(elements);
        styles
    }

    pub(super) fn get(&self, element: &Element) -> Option<&Style> {
        self.found.get(&std::ptr::from_ref(element))
    }

    fn walk(&mut self, elements: &[Element]) {
        for element in elements {
            match element {
                Element::Style {
                    by_type,
                    selectors,
                    properties,
                } => {
                    let rules = if *by_type {
                        &mut self.by_type
                    } else {
                        &mut self.by_name
                    };
                    for selector in selectors {
                        // only how it looks when nothing is done to it
                        let (selector, state) = selector
                            .split_once(':')
                            .unwrap_or((selector.as_str(), "default"));
                        if state == "default" {
                            let rule = rules.entry(selector.to_string()).or_default();
                            rule.extend(properties.iter().cloned());
                        }
                    }
                }
                Element::Container { elements, .. } | Element::ScrollContainer { elements, .. } => {
                    self.walk(elements)
                }
                _ => self.note(element),
            }
        }
    }

    /// Puts together the style of one element: for every kind, then for its
    /// kinds, then for its own name.
    fn note(&mut self, element: &Element) {
        let (kinds, name) = kind_of(element);
        let mut style = Style::new();
        for kind in std::iter::once("*").chain(kinds.iter().copied()) {
            if let Some(rule) = self.by_type.get(kind) {
                style.extend(rule.clone());
            }
        }
        for name in ["*", name] {
            if let Some(rule) = self.by_name.get(name) {
                style.extend(rule.clone());
            }
        }
        if !style.is_empty() {
            self.found.insert(std::ptr::from_ref(element), style);
        }
    }
}

/// The names an element's kind goes by, the wider first, and its own name.
pub(super) fn kind_of(element: &Element) -> (&'static [&'static str], &str) {
    match element {
        Element::Button { name, .. } => (&["button", "button_exit"], name),
        Element::ImageButton { name, .. } => (&["image_button", "image_button_exit"], name),
        Element::ItemImageButton { name, .. } => (&["image_button", "item_image_button"], name),
        Element::ButtonKey { name, .. } => (&["button", "button_key"], name),
        Element::Field { name, .. } => (&["field", "pwdfield", "textarea"], name),
        Element::Checkbox { name, .. } => (&["checkbox"], name),
        Element::Dropdown { name, .. } => (&["dropdown"], name),
        Element::TabHeader { name, .. } => (&["tabheader"], name),
        Element::Scrollbar { name, .. } => (&["scrollbar"], name),
        Element::TextList { name, .. } => (&["textlist"], name),
        Element::Table { name, .. } => (&["table"], name),
        Element::Hypertext { name, .. } => (&["hypertext"], name),
        Element::AnimatedImage { name, .. } => (&["animated_image"], name),
        Element::Model { name, .. } => (&["model"], name),
        Element::Label { .. } => (&["label"], ""),
        Element::VertLabel { .. } => (&["vertlabel"], ""),
        Element::Box { .. } => (&["box"], ""),
        Element::Image { .. } => (&["image"], ""),
        Element::ItemImage { .. } => (&["item_image"], ""),
        _ => (&[], ""),
    }
}
