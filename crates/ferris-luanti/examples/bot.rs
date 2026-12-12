//! A small bot: it joins, prints the chat, and answers commands that start
//! with `!`.
//!
//! ```sh
//! FERRIS_LUANTI_PASSWORD=secret cargo run --release -p ferris-luanti --example bot -- \
//!     host:port BotName --owner YourName
//! ```
//!
//! (PowerShell: `$env:FERRIS_LUANTI_PASSWORD = "secret"` first.)
//!
//! Anyone may use `!ping`, `!pos`, `!hp`, `!players`, `!inv` and `!help`. The
//! owner (`--owner`) may also use `!follow [name]`, `!goto X Y Z`, `!stop`,
//! `!dig X Y Z`, `!say TEXT` and `!quit`. Without `--owner` nobody can make it
//! act. It respawns when it dies.
//!
//! Flags:
//!
//! - `--owner NAME`: who may give it orders
//! - `--register`: allow making a new account (by default it only logs in)
//! - `--say TEXT`: say this once after joining (repeatable)
//! - `--duration SECONDS`: leave after this long (by default it stays until
//!   the server closes the connection, or Ctrl+C)
//! - `--no-reconnect`: do not come back after a lost connection (by default it
//!   tries three times, but not after a kick or a ban)
//!
//! What the bot says is read by the people on the server: only run it where a
//! bot is welcome.
//!
//! The program is the shape most bots take: one loop that waits for the next
//! event, for a timer that steps the walking, and for a signal to stop.

use std::process::ExitCode;
use std::time::Duration;

use ferris_luanti::path::{Follow, PathFollower};
use ferris_luanti::prelude::*;
use tokio::time::{Instant, MissedTickBehavior, interval, sleep_until};

/// How often the bot steps its walking, which is also about how often the
/// server wants to hear where the player is.
const TICK: Duration = Duration::from_millis(90);

/// How close it walks up to the player it follows, in nodes.
const FOLLOW_DISTANCE: f32 = 2.5;

/// How often it searches again for a way when it gets stuck.
const MAX_REPLANS: u8 = 3;

/// The longest reply, in characters. Servers limit a chat message (500 by
/// default); this stays well inside it.
const MAX_REPLY: usize = 300;

struct Options {
    address: String,
    name: String,
    owner: Option<String>,
    register: bool,
    say: Vec<String>,
    duration: Option<Duration>,
    reconnect: bool,
}

fn parse_args(args: impl IntoIterator<Item = String>) -> Result<Options, String> {
    let mut args = args.into_iter();
    let (Some(address), Some(name)) = (args.next(), args.next()) else {
        return Err(
            "usage: bot HOST:PORT NAME [--owner NAME] [--register] [--say TEXT] \
                    [--duration SECONDS] [--no-reconnect]"
                .to_string(),
        );
    };
    let mut options = Options {
        address,
        name,
        owner: None,
        register: false,
        say: Vec::new(),
        duration: None,
        reconnect: true,
    };
    while let Some(flag) = args.next() {
        let mut value = |what: &str| args.next().ok_or(format!("{flag} needs {what}"));
        match flag.as_str() {
            "--owner" => options.owner = Some(value("a name")?),
            "--say" => options.say.push(value("text")?),
            "--duration" => {
                let seconds: u64 = value("seconds")?
                    .parse()
                    .map_err(|_| "--duration needs a whole number of seconds".to_string())?;
                options.duration = Some(Duration::from_secs(seconds));
            }
            "--register" => options.register = true,
            "--no-reconnect" => options.reconnect = false,
            other => return Err(format!("unknown flag {other}")),
        }
    }
    Ok(options)
}

/// A command the bot understands.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Command {
    Ping,
    Help,
    Pos,
    Hp,
    Players,
    Inventory,
    /// Walk after a player: the one named, or whoever asked.
    Follow(Option<String>),
    /// Walk to the node there, where the feet should go (the air above the
    /// floor), by a path it finds.
    Goto(V3s16),
    Stop,
    Dig(V3s16),
    Say(String),
    Quit,
}

impl Command {
    /// Whether anyone may give it, as opposed to only the owner.
    fn is_public(&self) -> bool {
        matches!(
            self,
            Self::Ping | Self::Help | Self::Pos | Self::Hp | Self::Players | Self::Inventory
        )
    }
}

/// Why a line starting with `!` is not a command.
#[derive(Debug, PartialEq, Eq)]
enum ParseError {
    /// Not one the bot knows: perhaps another bot's.
    Unknown,
    /// One it knows, with the wrong arguments; this is how to use it.
    Usage(&'static str),
}

/// Who said a line of chat, and what. A server shows ordinary chat as
/// `<name> text` in a message with no sender.
fn speaker(sender: &str, message: &str) -> Option<(String, String)> {
    if !sender.is_empty() {
        return Some((sender.to_string(), message.to_string()));
    }
    let (name, text) = message.strip_prefix('<')?.split_once("> ")?;
    if name.is_empty() || name.contains(' ') {
        return None;
    }
    Some((name.to_string(), text.to_string()))
}

/// Reads a command from what someone said, or `None` if it is not for the
/// bot at all.
fn parse_command(text: &str) -> Option<Result<Command, ParseError>> {
    let body = text.trim().strip_prefix('!')?;
    let (word, args) = body.split_once(' ').unwrap_or((body, ""));
    let args = args.trim();
    Some(match word.to_ascii_lowercase().as_str() {
        "ping" => Ok(Command::Ping),
        "help" => Ok(Command::Help),
        "pos" => Ok(Command::Pos),
        "hp" => Ok(Command::Hp),
        "players" => Ok(Command::Players),
        "inv" => Ok(Command::Inventory),
        "stop" => Ok(Command::Stop),
        "quit" => Ok(Command::Quit),
        "follow" => Ok(Command::Follow(
            (!args.is_empty()).then(|| args.to_string()),
        )),
        "say" if !args.is_empty() => Ok(Command::Say(args.to_string())),
        "say" => Err(ParseError::Usage("!say TEXT")),
        "goto" => position(args)
            .map(Command::Goto)
            .ok_or(ParseError::Usage("!goto X Y Z")),
        "dig" => position(args)
            .map(Command::Dig)
            .ok_or(ParseError::Usage("!dig X Y Z")),
        _ => Err(ParseError::Unknown),
    })
}

/// Three whole numbers, such as `10 -3 25`.
fn position(args: &str) -> Option<V3s16> {
    let mut numbers = args.split([' ', ',']).filter(|s| !s.is_empty());
    let pos = V3s16 {
        x: numbers.next()?.parse().ok()?,
        y: numbers.next()?.parse().ok()?,
        z: numbers.next()?.parse().ok()?,
    };
    numbers.next().is_none().then_some(pos)
}

fn help(owner: bool) -> String {
    let mut text = String::from("I answer: !ping !pos !hp !players !inv !help");
    if owner {
        text.push_str(
            "; for my owner: !follow [name] !goto X Y Z !stop !dig X Y Z !say TEXT !quit",
        );
    }
    text
}

/// Shortens a reply, marking the cut, and keeps it from looking like a
/// command, so that two bots never answer each other for ever.
fn reply(text: &str) -> String {
    let mut out: String = if text.chars().count() > MAX_REPLY {
        let mut cut: String = text.chars().take(MAX_REPLY - 3).collect();
        cut.push_str("...");
        cut
    } else {
        text.to_string()
    };
    if out.starts_with('!') || out.starts_with('/') {
        out.insert(0, ' ');
    }
    out
}

/// What the bot is doing besides answering.
#[derive(Default)]
struct Mood {
    /// Whether it has got all the way in at least once.
    joined: bool,
    /// The player it follows.
    follow: Option<String>,
    /// Whether it has said it cannot see that player.
    complained: bool,
    /// Steps in a row in which it wanted to walk and got nowhere.
    stuck: u32,
    /// Where it was on the last step.
    last: Option<V3f>,
    /// The node it is digging.
    digging: Option<V3s16>,
    /// Where it is going by a path, if anywhere.
    goto: Option<Goto>,
}

struct Goto {
    target: V3s16,
    follower: PathFollower,
    /// How many times a new path was searched after getting stuck.
    replans: u8,
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    let options = match parse_args(std::env::args().skip(1)) {
        Ok(options) => options,
        Err(message) => {
            eprintln!("{message}");
            return ExitCode::from(2);
        }
    };
    match run(options).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("-- error: {error}");
            ExitCode::FAILURE
        }
    }
}

async fn run(options: Options) -> Result<(), Box<dyn std::error::Error>> {
    let mut config = Config::new(&options.name);
    config.intent = if options.register {
        AuthIntent::LoginOrRegister
    } else {
        AuthIntent::LoginOnly
    };
    // a bot that draws nothing has no use for the server's textures
    config.media = MediaPolicy::None;
    config.join_timeout = Some(Duration::from_secs(120));
    let password = std::env::var("FERRIS_LUANTI_PASSWORD").unwrap_or_default();

    let mut bot =
        Client::connect(&options.address, config, SrpLogin::new(password.clone())).await?;
    if options.reconnect {
        // come back after trouble, but not after a kick, which someone meant
        let mut policy = Reconnect::new();
        policy.server_request = true;
        policy.timed_out = true;
        policy.unexplained = true;
        policy.shutdown = true;
        policy.crash = true;
        policy.server_full = true;
        bot.set_reconnect(policy, move || SrpLogin::new(password.clone()));
    }

    let mut mood = Mood::default();
    let mut tick = interval(TICK);
    tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut last_tick = Instant::now();
    // counted from when it first gets in
    let mut deadline = None;
    let mut quit = false;

    while !quit {
        tokio::select! {
            event = bot.next_event() => match event? {
                Some(event) => {
                    if matches!(event, Event::Ready) && !mood.joined {
                        deadline = options.duration.map(|d| Instant::now() + d);
                    }
                    quit = on_event(&mut bot, &options, &mut mood, event).await?;
                }
                None if !mood.joined => return Err("could not join".into()),
                None => {
                    println!("-- the server closed the connection");
                    return Ok(());
                }
            },
            _ = tick.tick() => {
                let now = Instant::now();
                let dt = now.duration_since(last_tick).as_secs_f32();
                last_tick = now;
                step(&mut bot, &mut mood, dt).await;
            }
            _ = tokio::signal::ctrl_c() => {
                println!("-- interrupted");
                quit = true;
            }
            () = async {
                match deadline {
                    Some(at) => sleep_until(at).await,
                    None => std::future::pending().await,
                }
            } => {
                println!("-- time is up");
                quit = true;
            }
        }
    }
    let departure = bot.disconnect().await?;
    if departure.unsent_chat > 0 {
        println!("-- {} chat lines were never sent", departure.unsent_chat);
    }
    Ok(())
}

/// Reacts to one event. Returns whether the bot should leave.
async fn on_event(
    bot: &mut Client<SrpLogin>,
    options: &Options,
    mood: &mut Mood,
    event: Event,
) -> Result<bool, ClientError> {
    match event {
        Event::Ready => {
            println!("-- joined {} as {}", options.address, options.name);
            if !mood.joined {
                mood.joined = true;
                for text in &options.say {
                    say(bot, text).await?;
                }
            }
        }
        Event::Denied {
            reason,
            custom_reason,
            ..
        } => println!("-- refused: {reason:?} {custom_reason}"),
        Event::Reconnecting {
            cause,
            attempt,
            attempts,
            delay,
        } => {
            println!(
                "-- reconnecting in {} s ({cause:?}, try {attempt} of {attempts})",
                delay.as_secs()
            );
            // where it was going and what it was digging went with the old
            // session; whom it follows still holds
            mood.goto = None;
            mood.digging = None;
            mood.last = None;
            mood.stuck = 0;
            mood.complained = false;
        }
        Event::Chat {
            sender, message, ..
        } => {
            let message = unescape_enriched(&message);
            println!("{message}");
            let Some((who, text)) = speaker(&sender, &message) else {
                return Ok(false);
            };
            if who == options.name {
                return Ok(false);
            }
            let Some(parsed) = parse_command(&text) else {
                return Ok(false);
            };
            return on_command(bot, options, mood, &who, parsed).await;
        }
        Event::Died => {
            println!("-- died; respawning");
            bot.respawn().await?;
        }
        Event::DigFinishSent { pos } => {
            println!("-- finished digging {pos:?}; waiting for the server")
        }
        Event::NodeChanged { pos, node } if mood.digging == Some(pos) => {
            mood.digging = None;
            let gone = bot.session().node_name(node.content) == Some("air");
            let text = if gone {
                format!("dug {} {} {}", pos.x, pos.y, pos.z)
            } else {
                format!(
                    "the server changed {} {} {} but it is not gone",
                    pos.x, pos.y, pos.z
                )
            };
            say(bot, &text).await?;
        }
        Event::HealthChanged { hp, .. } => println!("-- hp {hp}"),
        Event::Moved { position, .. } => println!(
            "-- the server moved me to ({:.1}, {:.1}, {:.1})",
            position.x, position.y, position.z
        ),
        _ => {}
    }
    Ok(false)
}

/// Carries out a command. Returns whether the bot should leave.
async fn on_command(
    bot: &mut Client<SrpLogin>,
    options: &Options,
    mood: &mut Mood,
    who: &str,
    parsed: Result<Command, ParseError>,
) -> Result<bool, ClientError> {
    let command = match parsed {
        Ok(command) => command,
        Err(ParseError::Unknown) => return Ok(false), // not for us, perhaps
        Err(ParseError::Usage(usage)) => {
            say(bot, &format!("usage: {usage}")).await?;
            return Ok(false);
        }
    };
    if !command.is_public() && options.owner.as_deref() != Some(who) {
        println!("-- ignoring {command:?} from {who}");
        return Ok(false);
    }
    println!("-- {who}: {command:?}");
    let answer = match command {
        Command::Ping => "pong".to_string(),
        Command::Help => help(options.owner.is_some()),
        Command::Pos => match bot.session().player().position() {
            Some(p) => format!("I am at {:.1} {:.1} {:.1}", p.x, p.y, p.z),
            None => "I do not know where I am yet".to_string(),
        },
        Command::Hp => match bot.session().player().hp() {
            Some(hp) => format!("hp {hp}"),
            None => "I do not know".to_string(),
        },
        Command::Players => {
            let players = bot.session().world().players();
            let names: Vec<&str> = players.iter().map(String::as_str).take(15).collect();
            let more = players.len().saturating_sub(names.len());
            let mut text = format!("{} online: {}", players.len(), names.join(", "));
            if more > 0 {
                text.push_str(&format!(", ... and {more} more"));
            }
            text
        }
        Command::Inventory => {
            let items: Vec<String> = bot
                .session()
                .inventory()
                .list("main")
                .map(|list| {
                    list.items
                        .iter()
                        .filter(|i| !i.is_empty())
                        .map(|i| format!("{} x{}", i.name, i.count))
                        .collect()
                })
                .unwrap_or_default();
            if items.is_empty() {
                "I carry nothing".to_string()
            } else {
                items.join(", ")
            }
        }
        Command::Follow(target) => {
            let target = target.unwrap_or_else(|| who.to_string());
            mood.follow = Some(target.clone());
            mood.goto = None;
            mood.complained = false;
            format!("following {target}")
        }
        Command::Goto(target) => match bot.find_path(target, &PathOptions::default()) {
            Ok(path) => {
                let steps = path.len().saturating_sub(1);
                mood.follow = None;
                mood.goto = Some(Goto {
                    target,
                    follower: PathFollower::new(path),
                    replans: 0,
                });
                format!("going there, {steps} steps")
            }
            Err(error) => format!("cannot go there: {error}"),
        },
        Command::Stop => {
            mood.follow = None;
            mood.goto = None;
            "stopped".to_string()
        }
        Command::Dig(pos) => match bot.dig(pos).await {
            Ok(params) => {
                mood.digging = Some(pos);
                format!("digging, {:.1} s", params.time)
            }
            Err(error) => format!("cannot dig: {error}"),
        },
        Command::Say(text) => text,
        Command::Quit => {
            say(bot, "bye").await?;
            return Ok(true);
        }
    };
    say(bot, &answer).await?;
    Ok(false)
}

/// Says something, shortened, and not as a command.
async fn say(bot: &mut Client<SrpLogin>, text: &str) -> Result<(), ClientError> {
    match bot.send_chat(&reply(text)).await {
        // a full queue only means it is talking too much
        Err(ClientError::Chat(error)) => {
            eprintln!("-- not said: {error}");
            Ok(())
        }
        other => other,
    }
}

/// One step of walking: gravity always, and toward where it is going or
/// whom it follows.
async fn step(bot: &mut Client<SrpLogin>, mood: &mut Mood, dt: f32) {
    let Some(me) = bot.session().player().position() else {
        return;
    };
    let mut input = WalkInput::default();
    if let Some(goto) = mood.goto.as_mut() {
        match goto.follower.next_input(me, dt) {
            Follow::Walk(walk) => input = walk,
            Follow::Arrived => {
                mood.goto = None;
                let _ = say(bot, "arrived").await;
            }
            // stuck: the map may have changed, so look again, a few times
            _ => {
                let target = goto.target;
                let replans = goto.replans + 1;
                let found = (replans <= MAX_REPLANS)
                    .then(|| bot.find_path(target, &PathOptions::default()))
                    .and_then(Result::ok);
                match found {
                    Some(path) => {
                        mood.goto = Some(Goto {
                            target,
                            follower: PathFollower::new(path),
                            replans,
                        });
                    }
                    None => {
                        mood.goto = None;
                        let _ = say(bot, "I am stuck").await;
                    }
                }
            }
        }
    } else if let Some(name) = mood.follow.clone() {
        let target = bot
            .session()
            .world()
            .player_object(&name)
            .map(|o| o.position);
        match target {
            Some(target) => {
                mood.complained = false;
                let distance = (target.x - me.x).hypot(target.z - me.z);
                if distance > FOLLOW_DISTANCE {
                    input = WalkInput::toward(me, target);
                    // wanting to go and not getting anywhere: try jumping
                    let moved = mood
                        .last
                        .is_some_and(|l| (l.x - me.x).hypot(l.z - me.z) > 0.02);
                    mood.stuck = if moved { 0 } else { mood.stuck + 1 };
                    input.jump = mood.stuck >= 2;
                } else {
                    mood.stuck = 0;
                }
            }
            None if !mood.complained => {
                mood.complained = true;
                let _ = say(bot, &format!("I cannot see {name}")).await;
            }
            None => {}
        }
    }
    mood.last = Some(me);
    // The server sends only the map in the camera's view, so face the way
    // it walks, a little down at the ground.
    if input.speed > 0.0 {
        bot.set_look(20.0, input.heading);
    }
    // until the map has arrived there is nothing to stand on
    if bot.session().world().block_count() > 0 {
        let _ = bot.walk(input, dt.min(0.25));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    fn command(text: &str) -> Result<Command, ParseError> {
        parse_command(text).expect("addressed to the bot")
    }

    #[test]
    fn the_command_line_is_read() {
        let o = parse_args(args(&[
            "host:1",
            "Bot",
            "--owner",
            "alice",
            "--say",
            "hi",
            "--say",
            "there",
            "--duration",
            "30",
            "--register",
            "--no-reconnect",
        ]))
        .expect("a good command line");
        assert_eq!((o.address.as_str(), o.name.as_str()), ("host:1", "Bot"));
        assert_eq!(o.owner.as_deref(), Some("alice"));
        assert_eq!(o.say, ["hi", "there"]);
        assert_eq!(o.duration, Some(Duration::from_secs(30)));
        assert!(o.register && !o.reconnect);
    }

    #[test]
    fn by_default_it_only_logs_in_and_reconnects() {
        let o = parse_args(args(&["host", "Bot"])).expect("a good command line");
        assert!(!o.register && o.owner.is_none() && o.reconnect);
    }

    #[test]
    fn a_bad_command_line_is_explained() {
        for bad in [
            args(&[]),
            args(&["host"]),
            args(&["host", "Bot", "--owner"]),
            args(&["host", "Bot", "--duration", "soon"]),
            args(&["host", "Bot", "--fly"]),
        ] {
            assert!(parse_args(bad).is_err());
        }
    }

    #[test]
    fn ordinary_chat_names_its_speaker() {
        assert_eq!(
            speaker("", "<alice> !ping"),
            Some(("alice".into(), "!ping".into()))
        );
        assert_eq!(speaker("bob", "!pos"), Some(("bob".into(), "!pos".into())));
        // server messages and malformed lines have no speaker
        assert_eq!(speaker("", "alice joined the game"), None);
        assert_eq!(speaker("", "<> hi"), None);
        assert_eq!(speaker("", "<a b> hi"), None);
        assert_eq!(speaker("", "<alice>hi"), None);
    }

    #[test]
    fn commands_are_read_with_their_arguments() {
        assert_eq!(command("!ping"), Ok(Command::Ping));
        assert_eq!(command("  !PING  "), Ok(Command::Ping));
        assert_eq!(command("!follow"), Ok(Command::Follow(None)));
        assert_eq!(
            command("!follow  carol"),
            Ok(Command::Follow(Some("carol".into())))
        );
        assert_eq!(
            command("!say hello there"),
            Ok(Command::Say("hello there".into()))
        );
        assert_eq!(
            command("!dig 10 -3 25"),
            Ok(Command::Dig(V3s16 {
                x: 10,
                y: -3,
                z: 25
            }))
        );
        assert_eq!(
            command("!goto 1,2,3"),
            Ok(Command::Goto(V3s16 { x: 1, y: 2, z: 3 }))
        );
    }

    #[test]
    fn what_is_not_a_command_is_ignored_and_bad_ones_are_explained() {
        assert_eq!(parse_command("hello"), None);
        assert_eq!(parse_command("ping"), None);
        assert_eq!(command("!fly"), Err(ParseError::Unknown));
        assert_eq!(command("!say"), Err(ParseError::Usage("!say TEXT")));
        for bad in [
            "!dig",
            "!dig 1 2",
            "!dig a b c",
            "!dig 1 2 3 4",
            "!dig 99999 0 0",
        ] {
            assert_eq!(command(bad), Err(ParseError::Usage("!dig X Y Z")), "{bad}");
        }
    }

    #[test]
    fn only_the_owner_gives_orders() {
        assert!(Command::Ping.is_public() && Command::Inventory.is_public());
        assert!(!Command::Stop.is_public() && !Command::Quit.is_public());
        assert!(!Command::Say("x".into()).is_public());
    }

    #[test]
    fn a_reply_is_short_and_never_a_command() {
        assert_eq!(reply("pong"), "pong");
        assert_eq!(reply("!ping"), " !ping");
        assert_eq!(reply("/kill me"), " /kill me");
        let long = reply(&"a".repeat(1000));
        assert_eq!(long.chars().count(), MAX_REPLY);
        assert!(long.ends_with("..."));
    }
}
