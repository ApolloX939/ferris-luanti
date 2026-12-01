# [Ferris Luanti](../../README.md).SRP Oracle

Generates known-answer vectors for Ferris Luanti's SRP code from **Luanti's own implementation**, so the tests compare against the real thing and not against Ferris Luanti's reading of it.

`run.sh` downloads `src/util/srp.cpp` and `srp.h` from a Luanti release tag (they are LGPL and are not stored in this repository), compiles them unmodified with the stand-in headers in `shim/` and `harness.cpp`, and runs the result in a throwaway Docker container. `harness.cpp` drives Luanti's client and server SRP code with fixed secrets and prints the values; `to_rust.py` turns that into `crates/ferris-luanti-session/src/srp/{group,vectors}.rs`.

```sh
LUANTI_TAG=5.18.0 ./run.sh > vectors.txt
python3 to_rust.py work/srp.cpp vectors.txt ../../crates/ferris-luanti-session/src/srp
```

`work/` and `vectors.txt` are scratch output and are ignored by git.
