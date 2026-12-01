# PostgreSQL Test Database

A throwaway PostgreSQL for the tests of `ferris-luanti-storage`. Only Docker is needed for the database (Docker Desktop on Windows and macOS); the tests run with `cargo` on the host. From this folder:

```sh
docker compose up -d --wait    # start, and wait until it accepts connections
docker compose down            # stop, which also empties it
```

Then, from the repository root:

```sh
cargo test -p ferris-luanti-storage --test memory -- --ignored
```

Set `FERRIS_LUANTI_TEST_POSTGRES` to use another database (default `postgres://postgres@127.0.0.1:30432/ferris`). Only ever point this at a throwaway database.
