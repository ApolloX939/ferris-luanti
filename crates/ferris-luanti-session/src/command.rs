//! Chat commands: what a server answers, and its `/help` list.
//!
//! A reply is an ordinary chat line with nothing linking it to the command
//! that caused it, and mods word theirs as they like, so
//! [`Client::run_command`](crate::client::Client::run_command) collects the
//! server's lines for a while and only recognizes Luanti's own refusals.

use std::time::Duration;

use ferris_luanti_proto::formspec::{Element, FieldKind, Formspec};
use ferris_luanti_proto::message::ChatKind;
use ferris_luanti_proto::text::{translate_without_catalog, unescape_enriched};

/// The name of the form `/help` shows (`builtin/common/information_formspecs.lua`).
pub const HELP_FORMNAME: &str = "__builtin:help_cmds";

/// The color of a command in the help table that the player may run.
const ALLOWED_COLOR: &str = "#7F7";

/// How long to wait for a server's answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(default, deny_unknown_fields))]
pub struct ReplyTiming {
    /// The replies are taken to be complete once this long passes after one
    /// with no further one.
    #[cfg_attr(feature = "serde", serde(with = "crate::seconds"))]
    pub quiet: Duration,
    /// The longest to wait in all, and for the first reply.
    #[cfg_attr(feature = "serde", serde(with = "crate::seconds"))]
    pub limit: Duration,
}

impl Default for ReplyTiming {
    fn default() -> Self {
        Self {
            quiet: Duration::from_millis(500),
            limit: Duration::from_secs(5),
        }
    }
}

/// One of Luanti's own refusals of a command (`builtin/game/chat.lua`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum CommandFailure {
    /// There is no such command.
    Unknown,
    /// The player lacks a privilege the command needs.
    NoPermission,
    /// The command did not accept its parameters.
    BadUsage,
    /// There was no command name.
    Empty,
}

impl CommandFailure {
    /// The refusal a reply line is, if it is one of Luanti's.
    pub fn of(line: &str) -> Option<Self> {
        let text = line.strip_prefix("-!- ").unwrap_or(line);
        [
            ("Invalid command: ", Self::Unknown),
            ("Invalid command usage.", Self::BadUsage),
            ("Empty command.", Self::Empty),
            (
                "You don't have permission to run this command",
                Self::NoPermission,
            ),
        ]
        .into_iter()
        .find_map(|(start, failure)| text.starts_with(start).then_some(failure))
    }
}

/// What the server said after a command.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct CommandReply {
    /// The server's lines, in order, as plain text. Lines the server sent for
    /// other reasons in the meantime are among them: nothing tells them apart.
    pub lines: Vec<String>,
    /// Set if one of the lines is a refusal of Luanti's.
    pub failure: Option<CommandFailure>,
}

impl CommandReply {
    /// Adds a line, noting a refusal.
    pub(crate) fn push(&mut self, line: String) {
        self.failure = self.failure.or_else(|| CommandFailure::of(&line));
        self.lines.push(line);
    }
}

/// Why the command list could not be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum HelpError {
    /// The server did not show Luanti's help form in time: a game may replace
    /// `/help` with its own.
    NoForm,
    /// The server showed another form (such as the death screen) while the
    /// list was being read. Its [`Event::ShowFormspec`] is still to be read.
    ///
    /// [`Event::ShowFormspec`]: crate::session::Event::ShowFormspec
    Interrupted,
}

impl std::fmt::Display for HelpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::NoForm => "the server did not show its help form",
            Self::Interrupted => "another form interrupted the help form",
        })
    }
}

impl std::error::Error for HelpError {}

/// A command as `/help` describes it.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct CommandInfo {
    /// The mod that registered it (`*builtin*` for Luanti's own).
    pub mod_name: String,
    /// Its name, without the slash.
    pub name: String,
    /// Its parameters, as the mod describes them.
    pub params: String,
    /// Whether the player has the privileges to run it.
    pub allowed: bool,
    /// What it does.
    pub description: String,
}

/// A chat text without its color and translation escapes.
fn plain(text: &str) -> String {
    unescape_enriched(&translate_without_catalog(text))
}

/// The text of a chat message if it may be the server answering a command:
/// not a player's talk, a join or leave notice, or an announcement.
pub fn reply_line(kind: ChatKind, sender: &str, message: &str) -> Option<String> {
    if !matches!(kind, ChatKind::Raw | ChatKind::System) || !sender.is_empty() {
        return None;
    }
    let line = plain(message);
    (!line.starts_with('<') && !line.starts_with("*** ")).then_some(line)
}

/// The cells of the help form's table.
fn help_cells(formspec: &Formspec) -> Option<&[String]> {
    formspec.elements.iter().find_map(|element| match element {
        Element::Table { name, cells, .. } if name == "list" => Some(cells.as_slice()),
        _ => None,
    })
}

/// The commands in the `/help` form, each with its table row (counting from
/// 1), and no descriptions: the form shows only the selected row's. `None` if
/// this is not that form.
pub fn help_entries(formspec: &str) -> Option<Vec<(usize, CommandInfo)>> {
    let formspec = Formspec::parse(formspec);
    let mut mod_name = String::new();
    let mut entries = Vec::new();
    // each row is a color, a depth in the tree, a name and parameters; the
    // first is the heading
    for (index, row) in help_cells(&formspec)?
        .as_chunks::<4>()
        .0
        .iter()
        .enumerate()
        .skip(1)
    {
        let [color, depth, name, params] = row;
        if depth == "0" {
            mod_name = plain(name);
        } else {
            let info = CommandInfo {
                mod_name: mod_name.clone(),
                name: plain(name),
                params: plain(params),
                allowed: color == ALLOWED_COLOR,
                description: String::new(),
            };
            entries.push((index + 1, info));
        }
    }
    Some(entries)
}

/// The description the `/help` form shows for its selected row. `None` if this
/// is not that form, or no description box is in it.
pub fn help_description(formspec: &str) -> Option<String> {
    let formspec = Formspec::parse(formspec);
    help_cells(&formspec)?;
    formspec.elements.iter().find_map(|element| match element {
        Element::Field {
            kind: FieldKind::TextArea,
            default,
            ..
        } => Some(plain(default)),
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const ESC: char = '\x1b';

    /// A translated text the way the server writes it.
    fn t(text: &str) -> String {
        format!("{ESC}(T@__builtin){text}{ESC}E")
    }

    /// One with an argument, `@1`.
    fn t1(text: &str, argument: &str) -> String {
        format!("{ESC}(T@__builtin){text}{ESC}F{argument}{ESC}E{ESC}E")
    }

    #[test]
    fn server_lines_are_replies_and_players_talk_is_not() {
        let line = |kind, sender, text| reply_line(kind, sender, text);
        let status = "# Server: version: 5.18.0";
        assert_eq!(line(ChatKind::Raw, "", status), Some(status.into()));
        assert_eq!(
            line(ChatKind::System, "", "slow down"),
            Some("slow down".into())
        );
        let done = t("Done.");
        assert_eq!(line(ChatKind::Raw, "", &done), Some("Done.".into()));
        assert_eq!(line(ChatKind::Raw, "", "<bob> hi"), None);
        assert_eq!(line(ChatKind::Raw, "", "*** bob joined the game."), None);
        assert_eq!(line(ChatKind::Normal, "bob", "hi"), None);
        assert_eq!(line(ChatKind::Announce, "", "restart soon"), None);
    }

    #[test]
    fn the_standard_refusals_are_recognized() {
        let failure = |raw: &str| {
            let line = reply_line(ChatKind::Raw, "", raw).unwrap();
            CommandFailure::of(&line)
        };
        let unknown = format!("-!- {}", t1("Invalid command: ", "nope"));
        assert_eq!(failure(&unknown), Some(CommandFailure::Unknown));
        let empty = format!("-!- {}", t("Empty command."));
        assert_eq!(failure(&empty), Some(CommandFailure::Empty));
        let usage = format!("-!- {}", t("Invalid command usage."));
        assert_eq!(failure(&usage), Some(CommandFailure::BadUsage));
        let denied = t1(
            "You don't have permission to run this command (missing privileges: ",
            "ban",
        );
        assert_eq!(failure(&denied), Some(CommandFailure::NoPermission));
        assert_eq!(failure("# Server: version: 5.18.0"), None);
    }

    /// The shape of 5.18.0's `/help` form (`information_formspecs.lua`).
    fn help_form(description: &str) -> String {
        let rows = [
            format!("#FFF,0,{},{}", t("Command"), t("Parameters")),
            "#7AF,0,*builtin*,".into(),
            r"#BBB,1,ban,\[<name>\]".into(),
            "#7F7,1,help,all | <cmd>".into(),
            "#7AF,0,mymod,".into(),
            "#7F7,1,wave,".into(),
        ]
        .join(",");
        format!(
            "size[13,7.5]label[0,-0.1;Available commands]tablecolumns[color;tree;text;text]\
             table[0,0.5;12.8,4.8;list;{rows};0]box[0,5.5;12.8,1.5;]\
             textarea[0.35,5.55;12.9,1.7;;;{description}]button_exit[5,7;3,1;quit;Close]"
        )
    }

    #[test]
    fn the_help_form_lists_commands_with_their_row_mod_and_permission() {
        let entries = help_entries(&help_form("")).unwrap();
        let seen: Vec<_> = entries
            .iter()
            .map(|(row, c)| {
                (
                    *row,
                    c.mod_name.as_str(),
                    c.name.as_str(),
                    c.params.as_str(),
                    c.allowed,
                )
            })
            .collect();
        assert_eq!(
            seen,
            [
                (3, "*builtin*", "ban", "[<name>]", false),
                (4, "*builtin*", "help", "all | <cmd>", true),
                (6, "mymod", "wave", "", true),
            ]
        );
        assert!(entries.iter().all(|(_, c)| c.description.is_empty()));
    }

    #[test]
    fn the_help_form_shows_the_selected_commands_description() {
        let form = help_form(&t("Ban a player"));
        assert_eq!(help_description(&form), Some("Ban a player".into()));
    }

    #[test]
    fn a_form_without_the_command_table_is_not_the_help_form() {
        assert_eq!(help_entries("size[4,4]button[0,0;2,1;ok;OK]"), None);
        assert_eq!(help_description("size[4,4]"), None);
    }
}
