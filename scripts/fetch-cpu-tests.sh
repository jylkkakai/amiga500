#!/usr/bin/env bash
# Downloads test data for the 68000 into testdata/, which git ignores:
#  - the SingleStepTests/m68000 suite (MIT)
#  - the opcode map of SingleStepTests/680x0 (no license stated, so never commit it)
# On Windows, run it from Git Bash.
set -euo pipefail

DATA="$(cd "$(dirname "$0")/.." && pwd)/testdata"

SUITE_REPO=https://github.com/SingleStepTests/m68000.git
SUITE_COMMIT=64b253116a3de04aaac4346c43680960dc9b67e5
SUITE="$DATA/m68000"

MAP_COMMIT=e0d5ece9670205cc84a0101081837deb446f86a3
MAP_URL="https://raw.githubusercontent.com/SingleStepTests/680x0/$MAP_COMMIT/map/68000.official.json"
MAP="$DATA/opcodes-$MAP_COMMIT.json"

# The suite counts as present only when the checkout has finished.
if [ ! -f "$SUITE/.complete-$SUITE_COMMIT" ]; then
    rm -rf "$SUITE"
    mkdir -p "$SUITE"
    git -C "$SUITE" init -q
    git -C "$SUITE" fetch -q --depth 1 "$SUITE_REPO" "$SUITE_COMMIT"
    git -C "$SUITE" -c core.autocrlf=false checkout -q FETCH_HEAD
    touch "$SUITE/.complete-$SUITE_COMMIT"
fi

if [ ! -f "$MAP" ]; then
    curl -fsSL "$MAP_URL" -o "$MAP.part"
    mv "$MAP.part" "$MAP"
fi
cp "$MAP" "$DATA/opcodes.json"

echo "CPU test data is ready in $DATA"
