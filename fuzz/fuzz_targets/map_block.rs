#![no_main]

libfuzzer_sys::fuzz_target!(|data: &[u8]| ferris_luanti_fuzz::run("map_block", data));
