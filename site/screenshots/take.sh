#!/usr/bin/env bash
# Takes the screenshots of the README and the docs from the notes in library/, into target/doc-shots.
# convert.py then puts them into site/public/screenshots.
#   take.sh [path/to/ductus] [name]   (a build with --features test-hooks)
set -euo pipefail

cd "$(dirname "$0")/../.."
root=$PWD
binary=$(realpath "${1:-target/debug/ductus}")
if [ -z "${DUCTUS_PDFIUM:-}" ] && [ -d target/pdfium/lib ]; then
  export DUCTUS_PDFIUM=$PWD/target/pdfium/lib
fi
raw=$root/target/doc-shots
mkdir -p "$raw"

take() {
  local script=$1 sandbox
  sandbox=$(mktemp -d)
  mkdir "$sandbox/Documents"
  cp -r site/screenshots/library "$sandbox/Documents/Ductus"
  # Run from inside it, so the sidebar shows a short path; twice the pixels, for dense screens.
  (cd "$sandbox" && QT_QPA_PLATFORM=offscreen QT_SCALE_FACTOR=2 DUCTUS_UI_SCRIPT="$root/$script" DUCTUS_UI_SHOTS="$raw" \
    DUCTUS_LIBRARY="Documents/Ductus" DUCTUS_CONFIG_DIR="$sandbox/config" DUCTUS_DATA_DIR="$sandbox/data" \
    DUCTUS_CACHE_DIR="$sandbox/cache" timeout 120 "$binary" 2> "$raw/$(basename "$script").log") \
    || { echo "FAIL $script"; grep ERROR "$raw/$(basename "$script").log"; return 1; }
}

failed=0
pids=()
for script in site/screenshots/${2:-*}.uitest; do
  take "$script" &
  pids+=($!)
done
for pid in "${pids[@]}"; do wait "$pid" || failed=1; done
exit "$failed"
