//! The smallest useful program: log in, say hello, and print the chat.
//!
//! ```sh
//! FERRIS_LUANTI_PASSWORD=secret cargo run -p ferris-luanti --example hello -- host:port PlayerName
//! ```
//!
//! (PowerShell: `$env:FERRIS_LUANTI_PASSWORD = "secret"` first.) What it says is
//! visible to everyone on the server, so only point it at servers where that
//! is welcome. It logs in, or registers the account if the name is free.

use ferris_luanti::prelude::*;

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let (Some(addr), Some(name)) = (args.next(), args.next()) else {
        eprintln!("usage: hello HOST:PORT PLAYER   (password in FERRIS_LUANTI_PASSWORD)");
        return Ok(());
    };
    let password = std::env::var("FERRIS_LUANTI_PASSWORD").unwrap_or_default();

    // `login` connects, authenticates and waits for the join to finish
    let mut bot = Client::login(&addr, &name, password).await?;
    println!("-- joined {addr} as {name}");
    bot.send_chat("hello from Ferris").await?;

    // listen for a little while
    let listen = std::time::Duration::from_secs(10);
    let _ = tokio::time::timeout(listen, async {
        while let Some(event) = bot.next_event().await? {
            if let Event::Chat { message, .. } = event {
                println!("{}", unescape_enriched(&message));
            }
        }
        Ok::<(), ClientError>(())
    })
    .await;

    bot.disconnect().await?;
    Ok(())
}
