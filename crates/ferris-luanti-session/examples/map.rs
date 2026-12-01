//! Joins a server and prints a top-down picture of the map around the player.
//!
//! ```sh
//! FERRIS_LUANTI_PASSWORD=secret cargo run --release -p ferris-luanti-session \
//!     --example map -- host:port PlayerName [flags]
//! ```
//!
//! (On Windows PowerShell set the variable first: `$env:FERRIS_LUANTI_PASSWORD =
//! "secret"`.)
//!
//! For each column of nodes it shows the highest node that is not air, as a
//! letter (`.` air only, space not received yet). It logs in with an account
//! that must already exist; it never registers one unless you pass
//! `--register`. The password comes from the `FERRIS_LUANTI_PASSWORD` environment
//! variable.
//!
//! Flags:
//!
//! - `--range BLOCKS`: how far to ask the server to send, in blocks of 16
//!   nodes (default 4)
//! - `--radius NODES`: how far from the player to draw (default 24)
//! - `--wait SECONDS`: how long to let the map arrive (default 6)
//! - `--register`: allow registering a new account
//!
//! The account appears in the world while it is connected. Only point this
//! at servers where that is welcome.

use std::error::Error;
use std::time::Duration;

use ferris_luanti_proto::wire::V3s16;
use ferris_luanti_session::client::Client;
use ferris_luanti_session::session::{
    AuthIntent, AuthProvider, Config, Event, MediaPolicy, Session,
};
use ferris_luanti_session::srp::SrpLogin;
use ferris_luanti_session::world::offset;
use tokio::time::timeout;

/// One character for a node name.
fn symbol(name: &str) -> char {
    let short = name.rsplit(':').next().unwrap_or(name);
    match short {
        "air" => '.',
        "ignore" | "unknown" => '?',
        n if n.contains("water") => '~',
        n if n.contains("lava") => '!',
        n if n.contains("snow") || n.contains("ice") => '*',
        n if n.contains("sand") => 's',
        n if n.contains("stone") || n.contains("cobble") || n.contains("brick") => '#',
        n if n.contains("dirt") || n.contains("grass") => ':',
        n if n.contains("needles") || n.contains("leaves") || n.contains("bush") => '^',
        n if n.contains("tree") || n.contains("wood") || n.contains("trunk") => 'T',
        n => n.chars().next().map_or('?', |c| c.to_ascii_uppercase()),
    }
}

/// The highest node in the column at `(x, z)` that is not air, searching
/// down from `top`, or `None` if nothing in the column has been received.
fn surface<A: AuthProvider>(
    session: &Session<A>,
    x: i16,
    z: i16,
    top: i16,
    depth: i16,
) -> Option<(i16, char)> {
    let mut known = false;
    for y in (top.saturating_sub(depth)..=top).rev() {
        let Some(node) = session.world().node(V3s16 { x, y, z }) else {
            continue;
        };
        known = true;
        let name = session.node_name(node.content).unwrap_or("unknown");
        if name != "air" {
            return Some((y, symbol(name)));
        }
    }
    known.then_some((top.saturating_sub(depth), '.'))
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn Error>> {
    let mut args = std::env::args().skip(1);
    let (Some(addr), Some(name)) = (args.next(), args.next()) else {
        eprintln!("usage: map HOST:PORT PLAYER [flags]; see the file header");
        return Ok(());
    };
    let (mut range, mut radius, mut wait, mut register) = (4u8, 24i16, 6u64, false);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--range" => range = args.next().ok_or("--range needs a number")?.parse()?,
            "--radius" => radius = args.next().ok_or("--radius needs a number")?.parse()?,
            "--wait" => wait = args.next().ok_or("--wait needs seconds")?.parse()?,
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
    config.media = MediaPolicy::None;
    config.view_range = range;
    let password = std::env::var("FERRIS_LUANTI_PASSWORD").unwrap_or_default();
    let mut client = Client::connect(&addr, config, SrpLogin::new(password)).await?;

    // let the map arrive
    let mut blocks = 0usize;
    let _ = timeout(Duration::from_secs(wait), async {
        while let Ok(Some(event)) = client.next_event().await {
            if matches!(event, Event::BlockReceived { .. }) {
                blocks += 1;
            }
        }
    })
    .await;

    let session = client.session();
    let Some(position) = session.player().position() else {
        println!("the server has not placed the player yet");
        return Ok(());
    };
    println!(
        "player at ({:.1}, {:.1}, {:.1}); {} blocks received ({} stored)",
        position.x,
        position.y,
        position.z,
        blocks,
        session.world().block_count()
    );
    let (cx, cy, cz) = (
        position.x.floor() as i16,
        position.y.floor() as i16,
        position.z.floor() as i16,
    );
    for dz in (-radius..=radius).rev() {
        let mut line = String::new();
        for dx in -radius..=radius {
            let at = offset(
                V3s16 {
                    x: cx,
                    y: cy,
                    z: cz,
                },
                V3s16 { x: dx, y: 0, z: dz },
            );
            let c = match at {
                Some(p) if dx == 0 && dz == 0 => {
                    let _ = p;
                    '@'
                }
                Some(p) => surface(session, p.x, p.z, cy + 32, 64).map_or(' ', |(_, c)| c),
                None => ' ',
            };
            line.push(c);
        }
        println!("{line}");
    }
    client.disconnect().await?;
    Ok(())
}
