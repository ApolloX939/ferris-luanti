#!/usr/bin/env python3
"""Turns the oracle's output into Rust source for crates/ferris-luanti-session/src/srp/.

usage: to_rust.py <srp.cpp> <vectors.txt> <output dir>

Writes group.rs (the 2048-bit prime, copied mechanically from srp.cpp) and
vectors.rs (the known-answer vectors).
"""
import re
import sys

srp_cpp, vectors_txt, out_dir = sys.argv[1:4]

# --- the 2048-bit group -------------------------------------------------
src = open(srp_cpp, encoding="utf-8").read().splitlines()
i = next(k for k, line in enumerate(src) if "/* 2048 */" in line)
parts, k = [], i + 1
while True:
    parts += re.findall(r'"([0-9A-Fa-f]+)"', src[k])
    if src[k].strip().endswith('"2"},'):
        break
    k += 1
assert parts[-1] == "2"
n_hex = "".join(parts[:-1])
assert len(n_hex) == 512, len(n_hex)
body = "".join(f'    "{n_hex[j:j + 56]}",\n' for j in range(0, len(n_hex), 56))
open(f"{out_dir}/group.rs", "w", encoding="utf-8", newline="\n").write(
    "//! The 2048-bit SRP group Luanti uses (`SRP_NG_2048`).\n//!\n"
    "//! RFC 5054 Appendix A, copied mechanically from Luanti's `src/util/srp.cpp`\n"
    '//! (`global_Ng_constants`, the "2048" entry) by `tools/srp-oracle/to_rust.py`,\n'
    "//! so that no digit was typed by hand. A test checks that it is a 2048-bit\n"
    "//! safe prime.\n\n"
    "/// The prime `N`, as upper-case hex.\n"
    f"pub const N_HEX: &str = concat!(\n{body});\n\n"
    "/// The generator `g`.\npub const G: u8 = 2;\n"
)

# --- the vectors --------------------------------------------------------
def chunk(s):
    if len(s) <= 100:
        return f'"{s}"'
    pieces = [s[j:j + 96] for j in range(0, len(s), 96)]
    return "concat!(\n" + "".join(f'            "{p}",\n' for p in pieces) + "        )"

out = (
    "//! Known-answer vectors for SRP, produced by compiling Luanti's own\n"
    "//! `src/util/srp.cpp` (unmodified, with stand-in headers for its config and\n"
    "//! SHA-256 wrapper) and running it with fixed secrets, using\n"
    "//! `tools/srp-oracle`. They are outputs of the real implementation, not of\n"
    "//! Ferris Luanti's.\n//!\n"
    "//! Every field is lower-case hex. `name` is the player name as the client has\n"
    "//! it; the verifier and `x` use its lower-case form.\n\n"
    "/// One run of Luanti's SRP client and server with fixed secrets.\n"
    "pub struct Vector {\n    pub label: &'static str,\n    pub name: &'static str,\n"
    "    pub password_hex: &'static str,\n    pub salt: &'static str,\n"
    "    /// Client secret `a`.\n    pub a: &'static str,\n"
    "    /// Server secret `b`.\n    pub b: &'static str,\n"
    "    /// Verifier `v`.\n    pub v: &'static str,\n"
    "    /// Client public value `A`.\n    pub big_a: &'static str,\n"
    "    /// Server public value `B`.\n    pub big_b: &'static str,\n"
    "    /// Client proof `M`.\n    pub m: &'static str,\n"
    "    /// Session key `K`.\n    pub k: &'static str,\n"
    "    /// Server proof `H(A | M | K)`.\n    pub hamk: &'static str,\n}\n\n"
    "pub const VECTORS: &[Vector] = &[\n"
)
for case in open(vectors_txt, encoding="utf-8").read().split("CASE ")[1:]:
    lines = case.splitlines()
    d = dict(l.strip().split("=", 1) for l in lines[1:] if "=" in l)
    assert d["ok"] == "1", lines[0]
    out += (
        f'    Vector {{\n        label: "{lines[0].strip()}",\n        name: "{d["name"]}",\n'
        f'        password_hex: "{d["password_hex"]}",\n        salt: "{d["salt"]}",\n'
        f'        a: "{d["a"]}",\n        b: "{d["b"]}",\n'
    )
    for field, key in [("v", "v"), ("big_a", "A"), ("big_b", "B"), ("m", "M"), ("k", "K"), ("hamk", "HAMK")]:
        out += f"        {field}: {chunk(d[key])},\n"
    out += "    },\n"
out += "];\n"
open(f"{out_dir}/vectors.rs", "w", encoding="utf-8", newline="\n").write(out)
