#!/usr/bin/env bash
# Publishes the crates to crates.io, each after the ones it depends on.
#
# crates.io lets a new crate be published only so often (a burst of 5, then
# one every 10 minutes). When it says to wait, this waits and tries again. A
# version that is already there is skipped, so after any failure running it
# again picks up where it stopped.
#
# Needs CARGO_REGISTRY_TOKEN. FERRIS_LUANTI_PUBLISH_WAIT is the wait in
# seconds (600), and FERRIS_LUANTI_PUBLISH_TRIES how many times to wait for
# one crate (12).
set -u

crates=(
  ferris-luanti-proto
  ferris-luanti-render
  ferris-luanti-session
  ferris-luanti-storage
  ferris-luanti
  ferris-luanti-bindings
  ferris-luanti-client
  ferris-luanti-ipc
)
wait_seconds=${FERRIS_LUANTI_PUBLISH_WAIT:-600}
tries=${FERRIS_LUANTI_PUBLISH_TRIES:-12}

for crate in "${crates[@]}"; do
  waited=0
  while true; do
    echo "::group::publish $crate"
    output=$(cargo publish -p "$crate" 2>&1)
    status=$?
    echo "$output"
    echo "::endgroup::"
    if [ "$status" -eq 0 ]; then
      break
    fi
    if grep -qiE "already (exists|uploaded)" <<<"$output"; then
      echo "$crate is already there"
      break
    fi
    if grep -qiE "429|too many requests|published too many" <<<"$output" && [ "$waited" -lt "$tries" ]; then
      waited=$((waited + 1))
      echo "crates.io asks to wait: trying $crate again in $wait_seconds s ($waited of $tries)"
      sleep "$wait_seconds"
      continue
    fi
    echo "::error::could not publish $crate"
    exit 1
  done
done
