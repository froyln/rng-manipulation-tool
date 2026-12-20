#!/usr/bin/env bash
# Observe an Iced window and session teardown in a private X server.
set -euo pipefail
cd "$(dirname "$0")/.."
app=${RNG_TEST_DESKTOP:-"$PWD/desktop/target/release/rng-finder-desktop"}
[[ -x "$app" ]]
scratch=$(mktemp -d)
trap 'rm -rf -- "$scratch"' EXIT
# Xvfb has no window manager. Send its normal close request directly.
cc -x c - -o "$scratch/close-window" -lX11 <<'C'
#include <stdlib.h>
#include <X11/Xlib.h>
int main(int argc, char **argv) {
    Display *d = XOpenDisplay(NULL);
    if (!d || argc != 2) return 1;
    XEvent event = {0};
    event.xclient.type = ClientMessage;
    event.xclient.window = strtoul(argv[1], NULL, 10);
    event.xclient.message_type = XInternAtom(d, "WM_PROTOCOLS", False);
    event.xclient.format = 32;
    event.xclient.data.l[0] = XInternAtom(d, "WM_DELETE_WINDOW", False);
    event.xclient.data.l[1] = CurrentTime;
    int sent = XSendEvent(d, event.xclient.window, False, NoEventMask, &event);
    XCloseDisplay(d);
    return sent ? 0 : 1;
}
C
xvfb-run -a bash -eu -c '
    unset WAYLAND_DISPLAY
    export XDG_SESSION_TYPE=x11 TMPDIR="$2"
    args=()
    title="^World RNG Finder"
    if [[ ${RNG_TEST_TERRAIN_WINDOW:-0} == 1 ]]; then
        mkdir -p "$2/fixture/tools/rng_finder" "$2/evidence"
        args=(--registered-terrain "$2/fixture/tools/rng_finder" "$2/evidence")
        title="^World RNG Finder .*Registered Terrain"
    elif [[ ${RNG_TEST_REGISTERED_WINDOW:-0} == 1 ]]; then
        mkdir -p "$2/fixture/tools/rng_finder"
        printf -v pin "%064d" 0
        args=(--registered-witch "$2/fixture/tools/rng_finder" "$pin" "$pin" "$pin" "$pin")
        title="^World RNG Finder .*Registered Witch"
    fi
    PATH=/nonexistent "$1" "${args[@]}" &
    pid=$!
    trap "kill $pid 2>/dev/null || true; wait $pid || true" EXIT
    for ((attempt=0; attempt<300; attempt++)); do
        kill -0 "$pid"
        if id=$(xdotool search --all --onlyvisible --pid "$pid" --name "$title"); then
            echo "Mapped the Rust desktop window."
            "$2/close-window" "$id"
            for ((i=0; i<100; i++)); do
                if ! kill -0 "$pid" 2>/dev/null; then
                    wait "$pid"
                    trap - EXIT
                    exit 0
                fi
                sleep 0.1
            done
            echo "Desktop did not exit." >&2
            exit 1
        fi
        sleep 0.1
    done
    echo "Desktop window did not appear." >&2
    exit 1
' bash "$app" "$scratch"
if compgen -G "$scratch/rng-desktop-*" >/dev/null; then
    echo "Desktop leaked its session directory." >&2
    exit 1
fi
