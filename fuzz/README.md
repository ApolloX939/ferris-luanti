# Fuzzing

Each file in `fuzz_targets` hands what the fuzzer makes to one reader of outside
bytes. The readers live in `crates/ferris-luanti-fuzz`, where plain `cargo test`
also feeds them mangled and random input.

```sh
cargo install cargo-fuzz
cargo run -p ferris-luanti-fuzz --example corpus -- fuzz/corpus
cargo +nightly fuzz run packet fuzz/corpus/packet -- -max_total_time=60
```

CI runs every target for a short time on Linux.
