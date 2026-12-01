//! A small chat client: joins a server, prints the chat, and can say things
//! and run commands.
//!
//! ```sh
//! FERRIS_LUANTI_PASSWORD=secret cargo run --release -p ferris-luanti-session \
//!     --example chat -- host:port PlayerName [flags]
//! ```
//!
//! (On Windows PowerShell set the variable first: `$env:FERRIS_LUANTI_PASSWORD =
//! "secret"`.)
//!
//! It logs in with an account that must already exist; it never registers
//! one unless you pass `--register`. The password comes from the
//! `FERRIS_LUANTI_PASSWORD` environment variable.
//!
//! Flags:
//!
//! - `--say TEXT`: say this once the join is complete (can be repeated)
//! - `--cmd "NAME ARGS"`: run a server command, for example `--cmd "status"`
//!   or `--cmd "msg bob hello"` (can be repeated)
//! - `--listen SECONDS`: keep listening this long after the last of those
//!   (default 5)
//! - `--interactive`: read lines from standard input and send them (a line
//!   starting with `/` is a command) until it closes
//! - `--media`: also download the server's media (a chat client does not
//!   need it, so it is skipped by default)
//! - `--register`: allow registering a new account
//!
//! What you say is visible to everyone on the server. Only point it at
//! servers where that is welcome.

use std::error::Error;
use std::time::Duration;

use ferris_luanti_proto::text::unescape_enriched;
use ferris_luanti_session::client::Client;
use ferris_luanti_session::session::{AuthIntent, Config, Event, MediaPolicy};
use ferris_luanti_session::srp::SrpLogin;
use tokio::sync::mpsc;
use tokio::time::{Instant, sleep_until};

/// What to do once joined.
enum Action {
    Say(String),
    Command(String),
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn Error>> {
    let mut args = std::env::args().skip(1);
    let (Some(addr), Some(name)) = (args.next(), args.next()) else {
        eprintln!("usage: chat HOST:PORT PLAYER [flags]; see the file header");
        return Ok(());
    };
    let mut actions = Vec::new();
    let (mut listen, mut interactive, mut media, mut register) = (5u64, false, false, false);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--say" => actions.push(Action::Say(args.next().ok_or("--say needs text")?)),
            "--cmd" => actions.push(Action::Command(args.next().ok_or("--cmd needs a command")?)),
            "--listen" => listen = args.next().ok_or("--listen needs seconds")?.parse()?,
            "--interactive" => interactive = true,
            "--media" => media = true,
            "--register" => register = true,
            other => return Err(format!("unknown flag {other}").into()),
        }
    }

    let mut config = Config::new(&name);
    config.intent = if register {
        AuthIntent::LoginOrRegister
    } else {
        AuthIntent::LoginOnly
    };
    if !media {
        config.media = MediaPolicy::None;
    }
    config.join_timeout = Some(Duration::from_secs(120));
    let password = std::env::var("FERRIS_LUANTI_PASSWORD").unwrap_or_default();
    let mut client = Client::connect(&addr, config, SrpLogin::new(password)).await?;

    // join
    while let Some(event) = client.next_event().await? {
        if matches!(event, Event::Ready) {
            break;
        }
    }
    println!("-- joined {addr} as {name}");

    for action in actions {
        match action {
            Action::Say(text) => client.send_chat(&text).await?,
            Action::Command(line) => {
                let (command, rest) = line.split_once(' ').unwrap_or((&line, ""));
                client.send_command(command, rest).await?;
            }
        }
    }

    // lines from standard input, read on a thread because reading blocks
    let (lines_tx, mut lines) = mpsc::channel::<String>(16);
    if interactive {
        std::thread::spawn(move || {
            for line in std::io::stdin().lines().map_while(Result::ok) {
                if lines_tx.blocking_send(line).is_err() {
                    break;
                }
            }
        });
    } else {
        drop(lines_tx);
    }

    // When to stop listening: after `listen` seconds, or (interactively) that
    // long after standard input closes.
    let mut stop_at = (!interactive).then(|| Instant::now() + Duration::from_secs(listen));
    let mut stdin_open = interactive;
    loop {
        let deadline = stop_at.unwrap_or_else(|| Instant::now() + Duration::from_secs(3600));
        tokio::select! {
            event = client.next_event() => match event? {
                Some(Event::Chat { message, .. }) => println!("{}", unescape_enriched(&message)),
                Some(_) => {}
                None => {
                    println!("-- the server closed the connection");
                    break;
                }
            },
            line = lines.recv(), if stdin_open => match line {
                Some(line) => {
                    let result = match line.strip_prefix('/') {
                        Some(command) => {
                            let (command, rest) = command.split_once(' ').unwrap_or((command, ""));
                            client.send_command(command, rest).await
                        }
                        None => client.send_chat(&line).await,
                    };
                    if let Err(error) = result {
                        eprintln!("-- not sent: {error}");
                    }
                }
                None => {
                    stdin_open = false;
                    stop_at = Some(Instant::now() + Duration::from_secs(listen));
                }
            },
            () = sleep_until(deadline), if stop_at.is_some() => break,
        }
    }
    client.disconnect().await?;
    Ok(())
}
