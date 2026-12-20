#!/bin/sh
# Standalone checkout only. Never regenerate calculator identities on launch.
set -eu
tool=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
cd "$tool/../.."
app="$tool/desktop/target/release/rng-finder-desktop"
if [ ! -x "$app" ]; then
    printf '%s\n' 'Build the standalone desktop first. See README.md under Build and launch.' >&2
    exit 1
fi
exec "$app" "$@"
