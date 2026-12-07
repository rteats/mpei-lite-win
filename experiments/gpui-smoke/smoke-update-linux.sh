#!/usr/bin/env bash
# Synthetic updater window only. Output contains no user data.
set -euo pipefail
[[ $# == 2 && -x "$1" ]] || exit 2
if [[ -z ${DISPLAY:-} ]]; then
    exec xvfb-run -a -s '-screen 0 1280x800x24 -nolisten tcp' "$0" "$@"
fi
app=$(realpath "$1")
mkdir -p "$2"
out=$(realpath "$2")
unset WAYLAND_DISPLAY WAYLAND_SOCKET
export XDG_SESSION_TYPE=x11 LIBGL_ALWAYS_SOFTWARE=1 LC_ALL=C.UTF-8
if [[ -z ${VK_DRIVER_FILES:-} ]]; then
    # Debian and Ubuntu package lavapipe under different JSON filenames.
    shopt -s nullglob
    icds=(/usr/share/vulkan/icd.d/lvp_icd*.json /etc/vulkan/icd.d/lvp_icd*.json)
    [[ ${#icds[@]} -gt 0 ]] || { echo "Install the Mesa lavapipe Vulkan ICD." >&2; exit 1; }
    export VK_DRIVER_FILES="${icds[0]}"
fi
current=
pid=
scratch=$(mktemp -d)
cleanup() {
    if [[ -n $pid ]]; then kill "$pid" 2>/dev/null || true; wait "$pid" 2>/dev/null || true; fi
    rm -rf -- "$scratch"
}
trap cleanup EXIT
await_state() {
    for ((attempt=0; attempt<100; attempt++)); do
        if grep -Fqx "$1" "$current"; then return; fi
        kill -0 "$pid" 2>/dev/null || break
        sleep 0.05
    done
    cat "$current" >&2
    echo "Missing updater state: $1" >&2
    exit 1
}
start() {
    current="$out/$1.log"
    shift
    TMPDIR="$scratch" "$app" "$@" > "$current" 2>&1 &
    pid=$!
    wid=
    for ((attempt=0; attempt<160; attempt++)); do
        if ! kill -0 "$pid" 2>/dev/null; then break; fi
        if wid=$(xdotool search --onlyvisible --pid "$pid" --name '^MPEI Update Fixture$' | head -n1) &&
            [[ -n $wid ]]; then
            break
        fi
        sleep 0.05
    done
    if [[ -z $wid ]]; then
        cat "$current" >&2
        echo 'Updater window did not appear' >&2
        exit 1
    fi
    xdotool windowfocus --sync "$wid"
    await_state 'ready 2026.12.07.1'
    await_state 'specimen running 2026.12.07.1'
}
frame() {
    local path="$out/$1.png" expected=${2:-hidden} color
    # Startup title and state can be reported before the renderer presents.
    sleep 0.1
    for ((attempt=0; attempt<60; attempt++)); do
        if import -window "$wid" "$path" &&
            [[ $(identify -format '%k' "$path") -gt 100 ]]; then
            color=$(convert "$path" -depth 8 -format '%[hex:p{192,267}]' info:)
            if [[ $expected == offered && $color == 12665E ]] ||
                [[ $expected == hidden && $color != 12665E ]]; then
                return
            fi
        fi
        sleep 0.08
    done
    echo "No rendered updater frame: $1" >&2
    return 1
}
assert_no_stage() {
    if grep -Eq '^(staged |specimen exited |specimen promoted )' "$current" || compgen -G "$scratch/mpei-worker-proof-*" >/dev/null; then
        echo 'A fixture was staged without consent' >&2
        exit 1
    fi
}
click() { xdotool mousemove --window "$wid" "$1" "$2" click 1; }
stop() {
    xdotool key Escape
    for ((attempt=0; attempt<100; attempt++)); do
        if ! kill -0 "$pid" 2>/dev/null; then wait "$pid"; pid=; return; fi
        sleep 0.05
    done
    echo 'Fixture window did not close' >&2
    exit 1
}
start accepted
await_state 'checking 1'
xdotool key h
await_state 'responsive'
frame 01-checking
await_state 'offered 2026.12.07.2'
frame 02-offer offered
awk '/^checking 1$/{a=NR}
     /^responsive$/{b=NR}
     /^offered 2026\.12\.07\.2$/{c=NR}
     END{exit !(a && a<b && b<c)}' "$current"
assert_no_stage
click 67 284
await_state 'declined 2026.12.07.1'
assert_no_stage
frame 03-declined
xdotool key c c
await_state 'checking 3'
await_state 'stale ignored'
await_state 'offered 2026.12.07.2'
xdotool mousemove --window "$wid" 550 320
frame 03b-reoffered offered
click 173 284
await_state 'verified fixture 2026.12.07.2'
await_state 'installed 2026.12.07.2'
awk '/^specimen exited 2026\.12\.07\.1$/{a=NR}
     /^specimen promoted 2026\.12\.07\.2$/{b=NR}
     /^specimen launched 2026\.12\.07\.2$/{c=NR}
     /^installed 2026\.12\.07\.2$/{d=NR}
     END{exit !(a && a<b && b<c && c<d)}' "$current"
[[ $(grep -c '^staged ' "$current") == 1 ]]
frame 04-applied
stop
start rejected --unsigned
await_state 'rejected'
if grep -q '^offered ' "$current"; then echo 'Unsigned fixture exposed an update' >&2; exit 1; fi
assert_no_stage
frame 05-rejected
stop
start unavailable --none
await_state 'unavailable'
frame 06-unavailable
stop
start rollback --failed-relaunch
await_state 'offered 2026.12.07.2'
# A model trace can precede paint and input registration. The neutral
# cursor also keeps the button's hover color from defeating the pixel check.
xdotool mousemove --window "$wid" 550 320
frame 06b-rollback-offer offered
click 173 284
await_state 'restored executable 2026.12.07.1'
await_state 'launch failed 2026.12.07.1'
if grep -q '^installed 2026.12.07.2' "$current"; then echo 'Launch failure reported success' >&2; exit 1; fi
frame 07-restored
stop
start tampered --tampered
await_state 'rejected'
assert_no_stage
frame 08-tampered
stop
start wrong --wrong-key
await_state 'rejected'
assert_no_stage
frame 09-wrong-key
stop
echo 'Linux GPUI updater passed automatic discovery, consent, restart and separate trust cases.'
