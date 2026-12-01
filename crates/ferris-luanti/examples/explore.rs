//! Joins a server and prints what it can see: where the player is, its
//! health and inventory, the players on the server, and the objects and map
//! around it.
//!
//! ```sh
//! FERRIS_LUANTI_PASSWORD=secret cargo run -p ferris-luanti --example explore -- host:port PlayerName
//! ```
//!
//! It reads only; it says nothing and changes nothing.

use std::time::Duration;

use ferris_luanti::prelude::*;

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let (Some(addr), Some(name)) = (args.next(), args.next()) else {
        eprintln!("usage: explore HOST:PORT PLAYER   (password in FERRIS_LUANTI_PASSWORD)");
        return Ok(());
    };
    let password = std::env::var("FERRIS_LUANTI_PASSWORD").unwrap_or_default();

    // a program that only looks needs no media (textures, sounds)
    let mut config = Config::new(&name);
    config.media = MediaPolicy::None;
    config.view_range = 3;
    let mut bot = Client::connect(&addr, config, SrpLogin::new(password)).await?;
    bot.wait_ready().await?;

    // give the server a few seconds to send the map and the objects
    let _ = tokio::time::timeout(Duration::from_secs(6), async {
        while bot.next_event().await?.is_some() {}
        Ok::<(), ClientError>(())
    })
    .await;

    let s = bot.session();
    let me = s.player();
    println!("position {:?}, hp {:?}", me.position(), me.hp());
    println!("privileges {:?}", me.privileges());
    println!(
        "{} blocks of map, {} objects, players online: {:?}",
        s.world().block_count(),
        s.world().objects().count(),
        s.world().players()
    );
    for object in s.world().objects().take(10) {
        println!(
            "  {:>5} {:<24} at ({:.1}, {:.1}, {:.1}){}",
            object.id,
            object.name,
            object.position.x,
            object.position.y,
            object.position.z,
            if object.is_player { "  (player)" } else { "" }
        );
    }
    for list in s.inventory().lists() {
        let items: Vec<_> = list
            .items
            .iter()
            .filter(|i| !i.is_empty())
            .map(|i| format!("{} x{}", i.name, i.count))
            .collect();
        println!("inventory {}: {}", list.name, items.join(", "));
    }

    bot.disconnect().await?;
    Ok(())
}
