#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")"

cargo test --workspace

cli="target/release/awake"
if [[ ! -x "$cli" ]]; then
  cargo build --release -p awake-cli
fi

scratch="$(mktemp -d)"
trap 'rm -rf "$scratch"' EXIT

"$cli" schema > "$scratch/schema.json"
"$cli" --help --json | cmp - "$scratch/schema.json"
"$cli" --version | grep -q '"ok":true'

for bad in "" "ensure" "preflight extra" "install-skill codex"; do
  result=0
  "$cli" $bad > "$scratch/error.json" || result=$?
  test "$result" = 64
  grep -q INVALID_ARGUMENTS "$scratch/error.json"
done

if grep -q install-skill "$scratch/schema.json"; then
  echo "Unexpected install-skill in schema" >&2
  exit 1
fi

echo "All Rust unit tests and CLI contract checks passed."
