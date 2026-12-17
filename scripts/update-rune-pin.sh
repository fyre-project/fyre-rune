#!/usr/bin/env bash
# Weekly upstream pin updater for anomalyco/rune (pre-1.0 dev branch).
# Usage:
#   ./scripts/update-rune-pin.sh                # bump to latest anomalyco/rune dev HEAD
#   ./scripts/update-rune-pin.sh --rev <40-sha> # bump to a specific dev revision
#   ./scripts/update-rune-pin.sh --dry-run      # preview without editing files
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
REPO_URL="https://github.com/anomalyco/rune"
TARGET_REV=""
DRY_RUN=0

while [[ $# -gt 0 ]]; do
  case "$1" in
    --rev)
      TARGET_REV="${2:-}"
      shift 2
      ;;
    --dry-run)
      DRY_RUN=1
      shift
      ;;
    -h|--help)
      sed -n '2,6p' "$0"
      exit 0
      ;;
    *)
      echo "Unknown option: $1" >&2
      exit 2
      ;;
  esac
done

if [[ -z "${TARGET_REV}" ]]; then
  echo "Resolving latest anomalyco/rune dev commit..."
  TARGET_REV="$(git ls-remote "${REPO_URL}.git" refs/heads/dev | awk '{print $1}')"
fi

if [[ ! "${TARGET_REV}" =~ ^[0-9a-f]{40}$ ]]; then
  echo "ERROR: Expected a 40-char hex git rev, got: '${TARGET_REV}'" >&2
  exit 1
fi

CURRENT_REV="$(python3 -c '
import re, pathlib
text = pathlib.Path("'"${ROOT_DIR}/Cargo.toml"'").read_text()
m = re.search(r"github\.com/anomalyco/rune\"[^}]*rev\s*=\s*\"([0-9a-f]{40})\"", text)
print(m.group(1) if m else "")
')"

echo "Current Rune rev: ${CURRENT_REV:-<none>}"
echo "Target  Rune rev: ${TARGET_REV}"

if [[ "${CURRENT_REV}" == "${TARGET_REV}" ]]; then
  echo "Already pinned at ${TARGET_REV}."
  exit 0
fi

if [[ "${DRY_RUN}" -eq 1 ]]; then
  echo "[dry-run] Would update Cargo.toml pin ${CURRENT_REV} -> ${TARGET_REV}"
  exit 0
fi

python3 - "${ROOT_DIR}/Cargo.toml" "${TARGET_REV}" <<'PY'
import pathlib, re, sys
path = pathlib.Path(sys.argv[1])
rev = sys.argv[2]
text = path.read_text()
pattern = re.compile(r'(git\s*=\s*"https://github\.com/anomalyco/rune"[^}]*?rev\s*=\s*")[0-9a-f]{40}(")')
new_text, count = pattern.subn(rf'\g<1>{rev}\g<2>', text)
if count == 0:
    raise SystemExit("ERROR: Found 0 anomalyco/rune rev pins in Cargo.toml")
path.write_text(new_text)
print(f"Updated {count} anomalyco/rune pin(s) in {path} -> {rev}")
PY

echo "Checking upstream rust-toolchain.toml..."
UPSTREAM_CHANNEL="$(curl -fsSL "https://raw.githubusercontent.com/anomalyco/rune/${TARGET_REV}/rust-toolchain.toml" | awk -F'"' '/^channel/ {print $2; exit}' || true)"
if [[ -n "${UPSTREAM_CHANNEL}" ]]; then
  LOCAL_CHANNEL="$(awk -F'"' '/^channel/ {print $2; exit}' "${ROOT_DIR}/rust-toolchain.toml" || true)"
  if [[ "${UPSTREAM_CHANNEL}" != "${LOCAL_CHANNEL}" ]]; then
    echo "NOTE: Upstream rust-toolchain channel changed: ${LOCAL_CHANNEL} -> ${UPSTREAM_CHANNEL}"
    sed -i '' "s/channel = \"${LOCAL_CHANNEL}\"/channel = \"${UPSTREAM_CHANNEL}\"/" "${ROOT_DIR}/rust-toolchain.toml"
  fi
fi

cd "${ROOT_DIR}"
echo "Refreshing Cargo.lock for Rune crates..."
cargo update -p rune -p rune-kit -p rune-notify

echo "Verifying workspace tests & clippy..."
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace

if [[ -x "${ROOT_DIR}/scripts/run-tck-adapter.sh" ]]; then
  echo "Running fyre-tck adapter..."
  "${ROOT_DIR}/scripts/run-tck-adapter.sh"
fi

echo "Successfully bumped anomalyco/rune to ${TARGET_REV}."
