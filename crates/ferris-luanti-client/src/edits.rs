//! What the one in control has changed in a form and the server does not yet
//! show: it is put into the form before it is drawn or answered.

use std::collections::HashMap;

use ferris_luanti::proto::formspec::{Element, Formspec};

/// How one input of a form has been left.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Edit {
    /// What is written in a field.
    Text(String),
    Ticked(bool),
    /// A dropdown's choice, or a row of a list or table, counting from 1.
    Chosen(usize),
    /// Where a scrollbar is.
    Scrolled(i32),
}

/// What has been changed in one form.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Edits {
    /// By the name of the element.
    pub(crate) values: HashMap<String, Edit>,
    /// The first row to show of the lists and tables scrolled.
    pub(crate) rows: HashMap<String, usize>,
}

impl Edits {
    /// `spec` as it now stands.
    pub(crate) fn applied(&self, spec: &Formspec) -> Formspec {
        let mut spec = spec.clone();
        self.put(&mut spec.elements);
        spec
    }

    fn put(&self, elements: &mut [Element]) {
        for element in elements {
            match element {
                Element::Container { elements, .. } | Element::ScrollContainer { elements, .. } => {
                    self.put(elements)
                }
                Element::Field { name, default, .. } => {
                    if let Some(Edit::Text(text)) = self.values.get(name) {
                        default.clone_from(text);
                    }
                }
                Element::Checkbox { name, selected, .. } => {
                    if let Some(Edit::Ticked(ticked)) = self.values.get(name) {
                        *selected = *ticked;
                    }
                }
                Element::Dropdown { name, selected, .. } => {
                    if let Some(Edit::Chosen(chosen)) = self.values.get(name) {
                        *selected = Some(*chosen);
                    }
                }
                Element::TextList { name, selected, .. }
                | Element::Table { name, selected, .. } => {
                    if let Some(Edit::Chosen(chosen)) = self.values.get(name) {
                        *selected = *chosen;
                    }
                }
                Element::Scrollbar { name, value, .. } => {
                    if let Some(Edit::Scrolled(at)) = self.values.get(name) {
                        *value = *at;
                    }
                }
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use ferris_luanti::proto::formspec::Form;

    use super::*;

    #[test]
    fn what_was_changed_goes_with_the_next_answer() {
        let spec = Formspec::parse(
            "formspec_version[4]size[8,8]container[1,1]field[0,0;2,1;word;;]container_end[]\
             dropdown[1,3;3;kind;a,b;1]button_exit[1,5;2,1;ok;OK]",
        );
        let mut edits = Edits::default();
        edits
            .values
            .insert("word".into(), Edit::Text("hello".into()));
        edits.values.insert("kind".into(), Edit::Chosen(2));
        let answer = Form::new(edits.applied(&spec)).press("ok").unwrap();
        let said = |name: &str| answer.fields.get(name).map(String::as_str);
        assert_eq!(
            (said("word"), said("kind"), said("quit")),
            (Some("hello"), Some("b"), Some("true"))
        );
    }
}
