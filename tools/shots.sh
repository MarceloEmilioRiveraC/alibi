#!/usr/bin/env bash
# Pictures of given screens in the folder OUT: shots.sh name "arguments" [name "arguments"]...
out=$(cygpath -w "${OUT:?folder for the pictures}")
while [ $# -gt 1 ]; do
  bash "$(dirname "$0")/drive.sh" "$2" "wait 3; cpu 2; shot $out\\ui-$1.png" | sed "s/^/$1: /" &
  shift 2
done
wait
