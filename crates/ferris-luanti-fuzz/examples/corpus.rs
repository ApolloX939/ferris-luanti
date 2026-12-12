//! Writes each target's valid inputs into `<folder>/<target>/`, for the
//! fuzzer to start from: `cargo run -p ferris-luanti-fuzz --example corpus -- fuzz/corpus`.

use std::fs;
use std::path::PathBuf;

fn main() -> std::io::Result<()> {
    let Some(folder) = std::env::args().nth(1).map(PathBuf::from) else {
        eprintln!("give the folder to write into");
        std::process::exit(2);
    };
    for target in ferris_luanti_fuzz::targets() {
        let dir = folder.join(target.name);
        fs::create_dir_all(&dir)?;
        for (n, seed) in (target.seeds)().iter().enumerate() {
            fs::write(dir.join(format!("seed{n:03}")), seed)?;
        }
    }
    Ok(())
}
