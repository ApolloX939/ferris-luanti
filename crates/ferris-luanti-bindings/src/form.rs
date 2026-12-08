//! Answering a form as a player does, step by step.

use ferris_luanti::proto::formspec::{Form, Submission};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::Failure;

/// One thing done to a form. See the methods of
/// [`Form`](ferris_luanti::proto::formspec::Form).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub enum FormStep {
    /// Types into a field. Sends nothing by itself.
    SetText {
        /// The field.
        name: String,
        /// What to type.
        text: String,
    },
    /// Ticks or clears a checkbox.
    SetChecked {
        /// The checkbox.
        name: String,
        /// Whether to tick it.
        checked: bool,
    },
    /// Chooses an entry of a dropdown.
    SelectItem {
        /// The dropdown.
        name: String,
        /// The entry, from 1.
        index: usize,
    },
    /// Chooses a tab.
    SelectTab {
        /// The tab header.
        name: String,
        /// The tab, from 1.
        index: usize,
    },
    /// Moves a scrollbar.
    SetScroll {
        /// The scrollbar.
        name: String,
        /// Where to.
        value: i32,
    },
    /// Gives a key button a new key.
    SetKey {
        /// The button.
        name: String,
        /// The key, as Luanti names it.
        key: String,
    },
    /// Clicks a link in a hypertext.
    ClickAction {
        /// The hypertext.
        name: String,
        /// The action.
        action: String,
    },
    /// Selects a row of a table or text list.
    SelectRow {
        /// The table or list.
        name: String,
        /// The row, from 1.
        row: usize,
        /// Whether it is a double click.
        #[serde(default)]
        double_click: bool,
    },
    /// Presses a button.
    Press {
        /// The button.
        button: String,
    },
    /// Presses Enter in a field.
    Enter {
        /// The field.
        field: String,
    },
    /// Presses Enter with no field in focus.
    KeyEnter,
    /// Presses the up arrow.
    KeyUp,
    /// Presses the down arrow.
    KeyDown,
    /// Dismisses the form, as Escape does.
    Close,
    /// Sends the fields as they are.
    Submit,
}

/// What a program needs to know to answer a form.
pub(crate) fn describe(form: &Form) -> Value {
    let actions: serde_json::Map<_, _> = form
        .input_names()
        .filter(|name| !form.actions(name).is_empty())
        .map(|name| (name.to_string(), json!(form.actions(name))))
        .collect();
    json!({
        "formspec": form.formspec(),
        "inputs": form.input_names().collect::<Vec<_>>(),
        "buttons": form.button_names().collect::<Vec<_>>(),
        "actions": actions,
    })
}

/// Does all the steps, and gives the answers they send, in order. If one
/// cannot be done, there is nothing to send.
pub(crate) fn answers(mut form: Form, steps: &[FormStep]) -> Result<Vec<Submission>, Failure> {
    let mut sent = Vec::new();
    for step in steps {
        let nothing = || Failure::Invalid(format!("the form has nothing for {step:?}"));
        let answer = match step {
            FormStep::SetText { name, text } => {
                if !form.set_text(name, text) {
                    return Err(nothing());
                }
                continue;
            }
            FormStep::SetChecked { name, checked } => form.set_checked(name, *checked),
            FormStep::SelectItem { name, index } => form.select_item(name, *index),
            FormStep::SelectTab { name, index } => form.select_tab(name, *index),
            FormStep::SetScroll { name, value } => form.set_scroll(name, *value),
            FormStep::SetKey { name, key } => form.set_key(name, key),
            FormStep::ClickAction { name, action } => form.click_action(name, action),
            FormStep::SelectRow {
                name,
                row,
                double_click,
            } => form.select_row(name, *row, *double_click),
            FormStep::Press { button } => form.press(button),
            FormStep::Enter { field } => form.enter(field),
            FormStep::KeyEnter => Some(form.key_enter()),
            FormStep::KeyUp => Some(form.key_up()),
            FormStep::KeyDown => Some(form.key_down()),
            FormStep::Close => Some(form.close()),
            FormStep::Submit => Some(form.submit()),
        };
        sent.push(answer.ok_or_else(nothing)?);
    }
    Ok(sent)
}
