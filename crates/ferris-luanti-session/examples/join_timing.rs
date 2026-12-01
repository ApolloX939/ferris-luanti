//! Joins a server and prints how long each part of the join took.
//!
//! ```sh
//! FERRIS_LUANTI_PASSWORD=secret cargo run --release -p ferris-luanti-session \
//!     --example join_timing -- host:port PlayerName [flags]
//! ```
//!
//! (On Windows PowerShell set the variable first: `$env:FERRIS_LUANTI_PASSWORD =
//! "secret"`.)
//!
//! This logs in with an account that must already exist: it never registers
//! one, unless you pass `--register`. The password is read from the
//! `FERRIS_LUANTI_PASSWORD` environment variable so it does not end up in your shell
//! history or the process list. Set `FERRIS_LUANTI_CACHE_DIR` to use (and fill) a
//! media cache directory.
//!
//! Flags:
//!
//! - `--no-media`: skip all media (what a chat-only bot would do)
//! - `--deliver`: put file contents in events, as a program that uses them would
//! - `--parse-defs`: parse every item and node definition, to see what that costs
//! - `--validate`: have the session do that on receipt, as Luanti's client does
//! - `--no-http`: do not use remote media servers
//! - `--register`: allow registering a new account
//!
//! It joins the world, so other players on the server can see the account
//! arrive and leave. Only point it at servers you may do that on.

use std::error::Error;
use std::sync::Arc;
use std::time::{Duration, Instant};

use ferris_luanti_session::client::Client;
use ferris_luanti_session::media_cache::{DirMediaCache, MediaCache};
use ferris_luanti_session::session::{AuthIntent, Config, Event, MediaPolicy, MediaSource};
use ferris_luanti_session::srp::SrpLogin;

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn Error>> {
    let mut args = std::env::args().skip(1);
    let (Some(addr), Some(name)) = (args.next(), args.next()) else {
        eprintln!("usage: join_timing HOST:PORT PLAYER [flags]; see the file header");
        return Ok(());
    };
    let flags: Vec<String> = args.collect();
    let flag = |f: &str| flags.iter().any(|x| x == f);
    let password = std::env::var("FERRIS_LUANTI_PASSWORD").unwrap_or_default();

    let mut config = Config::new(&name);
    config.intent = if flag("--register") {
        AuthIntent::LoginOrRegister
    } else {
        AuthIntent::LoginOnly
    };
    if flag("--no-http") {
        config.remote_media = false;
    }
    if flag("--no-media") {
        config.media = MediaPolicy::None;
    }
    config.deliver_media = flag("--deliver");
    config.validate_definitions = flag("--validate");
    config.join_timeout = Some(Duration::from_secs(120));
    if let Ok(dir) = std::env::var("FERRIS_LUANTI_CACHE_DIR") {
        let cache: Arc<dyn MediaCache> = Arc::new(DirMediaCache::new(dir)?);
        config.media_cache = Some(cache);
    }

    let start = Instant::now();
    let stamp = |what: &str| println!("{:>8.2}s  {what}", start.elapsed().as_secs_f64());

    let mut client = Client::connect(&addr, config, SrpLogin::new(password)).await?;
    stamp("connected (UDP socket open, first packet sent)");

    let (mut announced, mut wanted) = (0usize, 0usize);
    let (mut cached, mut server, mut http, mut bytes) = (0usize, 0usize, 0usize, 0usize);
    let (mut first_media, mut last_media) = (None, None);
    let mut remote = String::new();
    while let Some(event) = client.next_event().await? {
        match event {
            Event::Authenticated { .. } => stamp("logged in"),
            Event::ItemDefinitions { count } => stamp(&format!("item definitions: {count}")),
            Event::NodeDefinitions { count } => stamp(&format!("node definitions: {count}")),
            Event::MediaAnnounced {
                count,
                wanted: w,
                remote_servers,
            } => {
                announced = count;
                wanted = w;
                remote = remote_servers;
                stamp(&format!("media announced: {count} files, {w} wanted"));
            }
            Event::MediaReceived { size, source, .. } => {
                match source {
                    MediaSource::Cache => cached += 1,
                    MediaSource::Server => server += 1,
                    MediaSource::Http => http += 1,
                    _ => {}
                }
                bytes += size;
                let now = start.elapsed();
                first_media.get_or_insert(now);
                last_media = Some(now);
            }
            Event::MediaRejected { name } => stamp(&format!("{name} failed its SHA-1 check")),
            Event::Ready => {
                stamp("CLIENT_READY sent: join complete");
                break;
            }
            _ => {}
        }
    }

    if flag("--parse-defs") {
        let session = client.session();
        let t = Instant::now();
        if let Some(items) = session.item_defs() {
            let all = items.parse_all()?;
            stamp(&format!(
                "parsed {} item definitions in {:?}",
                all.len(),
                t.elapsed()
            ));
        }
        let t = Instant::now();
        if let Some(nodes) = session.node_defs() {
            let all = nodes.parse_all()?;
            stamp(&format!(
                "parsed {} node definitions in {:?}",
                all.len(),
                t.elapsed()
            ));
        }
    }

    println!();
    println!(
        "media: {announced} announced, {wanted} wanted: {cached} from cache, {server} from the \
         game server, {http} over HTTP; {:.1} MB",
        bytes as f64 / 1e6
    );
    println!(
        "remote media servers: {}",
        if remote.trim().is_empty() {
            "none announced"
        } else {
            remote.trim()
        }
    );
    if let (Some(first), Some(last)) = (first_media, last_media) {
        println!(
            "media: first at {:.2}s, last at {:.2}s ({:.2}s apart)",
            first.as_secs_f64(),
            last.as_secs_f64(),
            (last - first).as_secs_f64()
        );
    }
    client.disconnect().await?;
    Ok(())
}
