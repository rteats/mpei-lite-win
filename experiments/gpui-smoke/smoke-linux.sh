#!/usr/bin/env bash
# Run only against the synthetic issue #18 demo. A fresh server is the default;
# --existing-display is for a dedicated virtual display created by the caller.
set -euo pipefail

usage() {
    echo "Usage: $0 [--existing-display] /path/to/gpui-smoke /path/to/evidence" >&2
    exit 2
}

if [[ ${1:-} != --existing-display ]]; then
    [[ $# == 2 ]] || usage
    exec xvfb-run -a -e /dev/stderr -s "-screen 0 1280x800x24 -nolisten tcp" \
        "$0" --existing-display "$@"
fi
shift
[[ $# == 2 && -x "$1" && -n ${DISPLAY:-} ]] || usage
app=$(realpath "$1")
mkdir -p "$2"
out=$(realpath "$2")
rm -f -- "$out"/{01-initial,02-clicked,03-keyboard,04-resized}.png

for command in xdotool xdpyinfo import identify convert vulkaninfo timeout; do
    command -v "$command" >/dev/null || { echo "Missing command: $command" >&2; exit 1; }
done
unset WAYLAND_DISPLAY WAYLAND_SOCKET
export XDG_SESSION_TYPE=x11 LIBGL_ALWAYS_SOFTWARE=1 LC_ALL=C.UTF-8
if [[ -z ${VK_DRIVER_FILES:-} ]]; then
    shopt -s nullglob
    icds=(/usr/share/vulkan/icd.d/lvp_icd*.json /etc/vulkan/icd.d/lvp_icd*.json)
    [[ ${#icds[@]} -gt 0 ]] || { echo "Install the Mesa lavapipe Vulkan ICD." >&2; exit 1; }
    export VK_DRIVER_FILES="${icds[0]}"
fi
scratch=$(mktemp -d)
pid=
cleanup() {
    local status=$?
    if [[ -n $pid ]]; then
        kill "$pid" 2>/dev/null || true
        wait "$pid" 2>/dev/null || true
    fi
    if (( status != 0 )); then
        if [[ -s "$scratch/frame.png" ]]; then
            cp "$scratch/frame.png" "$out/last-frame-on-failure.png" || true
        fi
        for log in "$out/app.log" "$out/events.log" "$out/vulkan.log"; do
            if [[ -f $log ]]; then tail -n 40 "$log" >&2; fi
        done
    fi
    rm -rf "$scratch"
}
trap cleanup EXIT
export XDG_RUNTIME_DIR="$scratch/runtime" XDG_CACHE_HOME="$scratch/cache"
mkdir -m 700 "$XDG_RUNTIME_DIR" "$XDG_CACHE_HOME"
xdpyinfo >"$out/display.log"
vulkaninfo --summary >"$out/vulkan.log" 2>&1
grep -q -E 'deviceType + = PHYSICAL_DEVICE_TYPE_CPU' "$out/vulkan.log"
grep -q -E 'deviceName + = llvmpipe' "$out/vulkan.log"

export MPEI_GPUI_TRACE="$out/events.log"
: >"$MPEI_GPUI_TRACE"
"$app" >"$out/app.log" 2>&1 &
pid=$!

wait_for() {
    local description=$1
    shift
    local deadline=$((SECONDS + 30))
    until "$@"; do
        if ! kill -0 "$pid" 2>/dev/null; then
            echo "GPUI process exited while waiting for $description" >&2
            return 1
        fi
        if (( SECONDS >= deadline )); then
            echo "Timed out waiting for $description" >&2
            return 1
        fi
        sleep 0.1
    done
}

window() {
    local ids
    ids=$(xdotool search --onlyvisible --name '^MPEI GPUI Feasibility$') || return 1
    [[ $ids != *$'\n'* ]] || return 1
    wid=$ids
}
trace_line() {
    grep -Fxq "$1" "$MPEI_GPUI_TRACE"
}
render_at_least() {
    awk -v width="$1" -v height="$2" \
        '$1 == "render" && $2 >= width && $3 >= height { ok=1 } END { exit !ok }' "$MPEI_GPUI_TRACE"
}
pixel() {
    # RGB bytes, with alpha dropped. The probe lies inside a flat fill, not
    # antialiased text or an edge where framebuffer rounding can vary.
    convert "$1" -alpha off -colorspace sRGB -depth 8 -format "%[hex:p{$2,$3}]" info:
}
painted() {
    local rgb=$1 badge=$2 dest=$3 min_w=$4 min_h=$5 w h actual badge_actual
    timeout 5s import -silent -window "$wid" "$scratch/frame.png" 2>/dev/null || return 1
    read -r w h < <(identify -format '%w %h\n' "$scratch/frame.png") || return 1
    (( w >= min_w && h >= min_h )) || return 1
    actual=$(pixel "$scratch/frame.png" 65 235) || return 1
    badge_actual=$(pixel "$scratch/frame.png" "$((w - 43))" 49) || return 1
    [[ ${actual,,} == "$rgb" && ${badge_actual,,} == "$badge" ]] || return 1
    cp "$scratch/frame.png" "$out/$dest"
    printf 'Screenshot %s: %sx%s, indicator #%s, layout #%s\n' "$dest" "$w" "$h" "$actual" "$badge_actual"
}

wait_for "visible GPUI window" window
timeout 5s xdotool windowfocus --sync "$wid"
wait_for "initial UI render" render_at_least 560 360
wait_for "initial indicator pixels" painted 4260b8 3b4b6a 01-initial.png 560 360

xdotool mousemove --window "$wid" 110 112 click 1
wait_for "native mouse click" trace_line 'click 1'
wait_for "click indicator pixels" painted 197557 3b4b6a 02-clicked.png 560 360

xdotool key --clearmodifiers k
wait_for "native keyboard input" trace_line 'key k'
wait_for "keyboard indicator pixels" painted ae5e19 3b4b6a 03-keyboard.png 560 360

timeout 5s xdotool windowsize --sync "$wid" 800 520
wait_for "resized UI render" render_at_least 750 500
wait_for "resized window pixels" painted ae5e19 76ad64 04-resized.png 750 500

for stage in 02-clicked 03-keyboard 04-resized; do
    if cmp -s "$out/01-initial.png" "$out/$stage.png"; then
        echo "Screenshot did not change: $stage" >&2
        exit 1
    fi
done
xdotool key --clearmodifiers Escape
closed() { ! kill -0 "$pid" 2>/dev/null; }
wait_for "normal window shutdown" closed
wait "$pid"
pid=
printf 'Linux GPUI X11 smoke passed (software Vulkan, click, keyboard, resize, screenshots).\n'
