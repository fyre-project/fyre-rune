#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
export FYRE_TCK_DIR="${FYRE_TCK_DIR:-${ROOT_DIR}/../fyre-tck}"

cd "$ROOT_DIR"

echo "==> Running fyre-rune TCK conformance adapter (FYRE_TCK_DIR=${FYRE_TCK_DIR})..."
cargo test -p fyre-rune --test tck_conformance
cargo test -p fyre-location -p fyre-motion -p fyre-notifications
echo "==> fyre-rune TCK conformance adapter PASSED!"
