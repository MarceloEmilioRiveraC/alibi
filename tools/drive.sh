#!/usr/bin/env bash
# drive.sh "arguments for alibi" "steps": see drive.ps1. The window opens outside the screen.
here=$(cygpath -w "$(cd "$(dirname "$0")" && pwd)")
exe=${EXE:-$here\\..\\target\\debug\\alibi.exe}
/c/Windows/System32/WindowsPowerShell/v1.0/powershell.exe -NoProfile -ExecutionPolicy Bypass \
  -File "$here\\drive.ps1" -Exe "$(cygpath -wa "$exe")" -Arguments "--away 1 $1" -Steps "$2"
