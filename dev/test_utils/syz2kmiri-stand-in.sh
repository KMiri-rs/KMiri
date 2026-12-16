#!/bin/sh
# Stands in for tool/syz2kmiri of the KMiri-rs repository in the user-script
# test: KMiri runs it on a `.syz` program, and it prints the steps of the
# `.steps.toml` file next to it.
case "$1" in
*.syz) exec cat "${1%.syz}.steps.toml" ;;
*) echo "not a .syz file: $1" >&2; exit 1 ;;
esac
