#![no_main]

libfuzzer_sys::fuzz_target!(|data: &[u8]| ferris_luanti_fuzz::run("connection", data));
