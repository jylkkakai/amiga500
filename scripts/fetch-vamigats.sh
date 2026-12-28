#!/usr/bin/env bash
# Downloads the parts of vAmigaTS (GPL-3.0) that apply to an A500 into
# testdata/, which git ignores: the test disks, their source, and the reference pictures for
# the original chip set. On Windows, run it from Git Bash.
set -euo pipefail

DATA="$(cd "$(dirname "$0")/.." && pwd)/testdata"
REPO=https://github.com/dirkwhoffmann/vAmigaTS.git
COMMIT=119af0adc097a93ce5b6d3bfd30f72efd44f0fa8
SUITE="$DATA/vAmigaTS"

if [ ! -f "$SUITE/.complete-$COMMIT" ]; then
    rm -rf "$SUITE"
    mkdir -p "$SUITE"
    git -C "$SUITE" init -q
    git -C "$SUITE" remote add origin "$REPO"
    git -C "$SUITE" config core.longpaths true
    git -C "$SUITE" config core.autocrlf false
    # Without the variable, Git Bash turns the patterns into Windows paths.
    (cd "$SUITE" && MSYS_NO_PATHCONV=1 git sparse-checkout set --no-cone \
        '*.adf' '*.s' '*.i' '*.raw' '*.retrosh' '/README.md' '/LICENSE' \
        '!*_ecs.*' '!*_plus.*' '!*_aga.*' '!*_68010.*' '!*_68020.*' \
        '!/FPU/' '!/CPU/68010/' '!/CPU/68020/' '!/CPU/MMU30/')
    git -C "$SUITE" fetch -q --depth 1 --filter=blob:none origin "$COMMIT"
    git -C "$SUITE" checkout -q FETCH_HEAD
    touch "$SUITE/.complete-$COMMIT"
fi

echo "vAmigaTS is ready in $SUITE"
