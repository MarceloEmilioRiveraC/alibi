#!/usr/bin/env bash
# Builds the window and prints only what needs attention.
export PATH="$HOME/.cargo/bin:$PATH"
cd "$(dirname "$0")/.."
cargo build -p alibi-app -j 8 --message-format short 2>&1 | grep -E "error|crates.alibi-app.*warning|Finished" | head -${1:-40}
