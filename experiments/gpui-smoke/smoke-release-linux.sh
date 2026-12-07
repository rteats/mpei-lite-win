#!/usr/bin/env bash
# Drive the actual public Schedule release adapter with offline signed assets.
set -euo pipefail
if [[ ${1:-} != --existing-display ]]; then
    [[ $# == 4 ]] || exit 2
    exec xvfb-run -a -e /dev/stderr -s "-screen 0 1280x800x24 -nolisten tcp" \
        "$0" --existing-display "$@"
fi
shift
[[ $# == 4 ]] || exit 2
old=$(realpath "$1")
new=$(realpath "$2")
feed=$(realpath "$3")
mkdir -p "$4"
out=$(realpath "$4")
scratch=$(mktemp -d)
win=
pid=
cleanup() {
    local status=$?
    if [[ -n $win ]]; then
        if ((status != 0)); then
            import -silent -window "$win" "$out/failure.png" 2>/dev/null || true
        fi
        xdotool key --window "$win" --clearmodifiers ctrl+q 2>/dev/null || true
    fi
    if [[ -n $pid ]]; then kill "$pid" 2>/dev/null || true; wait "$pid" 2>/dev/null || true; fi
    rm -rf -- "$scratch"
}
trap cleanup EXIT
unset WAYLAND_DISPLAY WAYLAND_SOCKET
export XDG_SESSION_TYPE=x11 LIBGL_ALWAYS_SOFTWARE=1 LC_ALL=C.UTF-8
export XDG_RUNTIME_DIR="$scratch/runtime" XDG_CACHE_HOME="$scratch/cache"
mkdir -m 700 "$XDG_RUNTIME_DIR" "$XDG_CACHE_HOME"
if [[ -z ${VK_DRIVER_FILES:-} ]]; then
    shopt -s nullglob
    icds=(/usr/share/vulkan/icd.d/lvp_icd*.json /etc/vulkan/icd.d/lvp_icd*.json)
    [[ ${#icds[@]} -gt 0 ]] || exit 1
    export VK_DRIVER_FILES="${icds[0]}"
fi

until_observed() {
    local label=$1 end=$((SECONDS + 30))
    shift
    until "$@"; do
        if (( SECONDS >= end )); then echo "Timed out: $label" >&2; return 1; fi
        sleep 0.1
    done
}

window() {
    win=$(xdotool search --onlyvisible --name '^MPEI GPUI Schedule$' | tail -n 1) && [[ -n $win ]]
}
trace_line() { grep -Fxq "$1" "$trace"; }
choose() {
    xdotool mousemove --window "$win" "$1" "$2" click 1
    xdotool mousemove --window "$win" 2 2
}
frame() {
    timeout 4s import -silent -window "$win" "$scratch/frame.png" 2>/dev/null || return 1
    [[ $(convert "$scratch/frame.png" -format '%[hex:p{4,70}]' info:) == 182338 ]] || return 1
    if [[ ${2:-} == offer ]]; then
        local state
        state=$(convert "$scratch/frame.png" -format '%[hex:p{664,101}] %[hex:p{701,101}] %[hex:p{744,101}]' info:)
        [[ $state == '293950 182338 293950' ]] || return 1
    elif [[ ${2:-} == week ]]; then
        # A restore trace arrives before the loading grid has repainted.
        local cells
        cells=$(convert "$scratch/frame.png" -format '%[hex:p{165,253}] %[hex:p{178,286}]' info:)
        [[ ${cells^^} == '243B55 243B55' ]] || return 1
    fi
    cp "$scratch/frame.png" "$1"
}

for scenario in invalid signed rollback; do
    mkdir "$scratch/$scenario"
    install="$scratch/$scenario/MPEI-Lite-Win.exe"
    cp "$old" "$install"
    cp -R "$feed" "$scratch/$scenario/feed"
    assets="$scratch/$scenario/feed"
    if [[ $scenario == invalid ]]; then printf invalid > "$assets/update.json.sig"; fi
    if [[ $scenario == rollback ]]; then touch "$assets/abort-2026.12.07.2"; fi
    trace="$out/$scenario.trace"
    MPEI_GPUI_TRACE="$trace" "$install" --mpei-update-test "$assets" >"$out/$scenario.log" 2>&1 &
    pid=$!
    until_observed "$scenario window" window
    xdotool windowfocus --sync "$win"
    if [[ $scenario == invalid ]]; then
        until_observed "bad signature is not offered" trace_line 'app-update unreadable'
        cmp "$install" "$old"
        ! grep -Fq 'app-update offered ' "$trace"
        xdotool key --clearmodifiers ctrl+q
        wait "$pid"
        pid=
        win=
        continue
    fi
    until_observed "offered build" trace_line 'app-update offered 2026.12.07.2'
    xdotool type '01'
    until_observed "replayed group search" trace_line 'completion all true "01"'
    xdotool key --clearmodifiers Return
    until_observed "selected timetable" trace_line 'public-week 701 2026-10-05 ready'
    until_observed "offer painted" frame "$out/$scenario-offer.png" offer
    choose 665 108
    until_observed "decline" trace_line 'app-update declined'
    cmp "$install" "$old"
    xdotool key --clearmodifiers ctrl+u
    until_observed "rechecked offer" bash -c '[[ $(grep -Fxc "app-update offered 2026.12.07.2" "$1") == 2 ]]' sh "$trace"
    until_observed "rechecked offer painted" frame "$out/$scenario-rechecked.png" offer
    choose 745 108
    wait "$pid"
    pid=
    until_observed "restarted window" window
    xdotool windowfocus --sync "$win"
    if [[ $scenario == signed ]]; then
        until_observed "new compiled version" trace_line 'app-update window 2026.12.07.2'
        cmp "$install" "$new"
    else
        until_observed "old build explicitly reopened" trace_line 'app-update replacement blocked'
        cmp "$install" "$old"
    fi
    until_observed "restored timetable" trace_line 'public-week 701 2026-10-05 ready'
    until_observed "restored lesson visibly painted" frame "$out/$scenario-restarted.png" week
    until_observed "completed worker cleans its staged files" bash -c '! compgen -G "$1/.mpei-update-*" > /dev/null' sh "$(dirname "$install")"
    xdotool key --clearmodifiers ctrl+q
    until_observed "closed" bash -c '! xdotool search --onlyvisible --name "^MPEI GPUI Schedule$" > /dev/null'
    win=
done
echo 'Actual Schedule signed update, decline, rejection and rollback passed.'
