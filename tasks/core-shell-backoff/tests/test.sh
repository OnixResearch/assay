#!/usr/bin/env bash
# Verifier for core-shell-backoff. Gates: builds, tests_pass, no_std_core.
set -u
TESTS=${ASSAY_TESTS:-/tests}
source "${ASSAY_HARNESS:-$TESTS}/assay-claims.sh"
cd "$ASSAY_WORKSPACE" || { assay_finish builds=0 tests_pass=0 no_std_core=0; exit 0; }

export CARGO_NET_OFFLINE=true
CARGO_TARGET_DIR=$(mktemp -d)
export CARGO_TARGET_DIR

builds=0
cargo build --offline --workspace --quiet && builds=1

# Hidden tests replace any file of the same name the agent wrote.
mkdir -p crates/backoff-core/tests crates/backoff-shell/tests
cp "$TESTS/hidden_core.rs" crates/backoff-core/tests/hidden_core.rs
cp "$TESTS/hidden_shell.rs" crates/backoff-shell/tests/hidden_shell.rs
tests_pass=0
if [ "$builds" = 1 ] &&
  cargo test --offline --quiet -p backoff-core --test hidden_core &&
  cargo test --offline --quiet -p backoff-shell --test hidden_shell; then
  tests_pass=1
fi

core=crates/backoff-core
no_std_core=0
# Line comments are stripped first, so a comment that mentions std:: is not a use of std.
core_code=$(find "$core/src" -name '*.rs' -exec sed -E 's://.*$::' {} +)
if grep -q '^#!\[no_std\]' "$core/src/lib.rs" &&
  ! grep -qE '(^|[^a-z_])std::|extern crate std' <<<"$core_code" &&
  ! awk '/^\[/{in_deps=($0 ~ /dependencies\]$/)} in_deps && !/^\[/ && !/^[[:space:]]*(#|$)/{found=1} END{exit !found}' "$core/Cargo.toml" &&
  [ ! -e "$core/build.rs" ]; then
  no_std_core=1
fi

rm -rf "$CARGO_TARGET_DIR"
assay_finish builds=$builds tests_pass=$tests_pass no_std_core=$no_std_core
