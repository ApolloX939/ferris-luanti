//! Running chat commands a step at a time, for a program that has other
//! things to do while the server answers. [`Client::run_command`] and
//! [`Client::list_commands`] do all of it.
//!
//! Give each [`hear`](CommandRun::hear) the events read after it was begun,
//! until [`due`](CommandRun::due) passes. Replies cannot be told apart, so
//! only one command should be under way at a time.

use ferris_luanti_proto::formspec::Submission;
use tokio::time::Instant;

use super::{Client, ClientError};
use crate::command::{
    CommandInfo, CommandReply, HELP_FORMNAME, HelpError, ReplyTiming, help_description,
    help_entries, reply_line,
};
use crate::session::{AuthProvider, Event};

/// A command whose answer is being collected.
#[derive(Debug)]
pub struct CommandRun {
    reply: CommandReply,
    timing: ReplyTiming,
    limit: Instant,
    until: Instant,
}

impl CommandRun {
    /// Sends the command.
    pub async fn begin<A: AuthProvider>(
        client: &mut Client<A>,
        command: &str,
        args: &str,
        timing: ReplyTiming,
    ) -> Result<Self, ClientError> {
        // what has already arrived is no answer to this
        client.hold_waiting_events();
        client.send_command(command, args).await?;
        let limit = Instant::now() + timing.limit;
        Ok(Self {
            reply: CommandReply::default(),
            timing,
            limit,
            until: limit,
        })
    }

    /// When the answer is taken to be complete.
    pub fn due(&self) -> Instant {
        self.until
    }

    /// Takes in an event, which may be a line of the answer.
    pub fn hear(&mut self, event: &Event) {
        if let Event::Chat {
            kind,
            sender,
            message,
            ..
        } = event
            && let Some(line) = reply_line(*kind, sender, message)
        {
            self.reply.push(line);
            self.until = self.limit.min(Instant::now() + self.timing.quiet);
        }
    }

    /// The answer as far as it has come.
    pub fn finish(self) -> CommandReply {
        self.reply
    }
}

/// The server's list of commands being read from its `/help` form.
#[derive(Debug)]
pub struct CommandListing {
    timing: ReplyTiming,
    until: Instant,
    /// The rows still to ask about, once the form has been shown.
    rows: Option<std::vec::IntoIter<(usize, CommandInfo)>>,
    /// The row asked about.
    asked: Option<CommandInfo>,
    commands: Vec<CommandInfo>,
}

impl CommandListing {
    /// Asks the server for its help.
    pub async fn begin<A: AuthProvider>(
        client: &mut Client<A>,
        timing: ReplyTiming,
    ) -> Result<Self, ClientError> {
        client.hold_waiting_events();
        client.send_command("help", "").await?;
        Ok(Self {
            timing,
            until: Instant::now() + timing.limit,
            rows: None,
            asked: None,
            commands: Vec::new(),
        })
    }

    /// When the server is taken not to be answering:
    /// [`HelpError::NoForm`].
    pub fn due(&self) -> Instant {
        self.until
    }

    /// Whether an event is the form the listing is reading.
    pub fn claims(event: &Event) -> bool {
        matches!(
            event,
            Event::ShowFormspec { formname, formspec }
                if formname == HELP_FORMNAME && !formspec.is_empty()
        )
    }

    /// Takes in an event, and asks for what is next. The commands once all
    /// are read.
    pub async fn hear<A: AuthProvider>(
        &mut self,
        client: &mut Client<A>,
        event: &Event,
    ) -> Result<Option<Vec<CommandInfo>>, ClientError> {
        let form = match event {
            Event::ShowFormspec { formspec, .. } if Self::claims(event) => formspec,
            Event::ShowFormspec { .. } => return Err(HelpError::Interrupted.into()),
            _ => return Ok(None),
        };
        if let Some(mut info) = self.asked.take() {
            info.description = help_description(form).ok_or(HelpError::NoForm)?;
            self.commands.push(info);
        }
        let rows = match &mut self.rows {
            Some(rows) => rows,
            rows @ None => {
                let entries = help_entries(form).ok_or(HelpError::NoForm)?;
                self.commands.reserve(entries.len());
                rows.insert(entries.into_iter())
            }
        };
        if let Some((row, info)) = rows.next() {
            self.asked = Some(info);
            answer_help(client, "list", &format!("CHG:{row}:1")).await?;
            self.until = Instant::now() + self.timing.limit;
            return Ok(None);
        }
        answer_help(client, "quit", "true").await?;
        Ok(Some(std::mem::take(&mut self.commands)))
    }

    /// Gives the listing up, closing the form if the server has shown it.
    pub async fn cancel<A: AuthProvider>(self, client: &mut Client<A>) -> Result<(), ClientError> {
        match self.rows {
            Some(_) => answer_help(client, "quit", "true").await,
            None => Ok(()),
        }
    }
}

async fn answer_help<A: AuthProvider>(
    client: &mut Client<A>,
    field: &str,
    value: &str,
) -> Result<(), ClientError> {
    let fields = [(field.to_string(), value.to_string())].into();
    client
        .send_form_fields(HELP_FORMNAME, &Submission { fields })
        .await
}
