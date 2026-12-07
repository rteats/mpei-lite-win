#!/usr/bin/env bash
# Native GPUI updater test using only disposable, locally compiled builds.
set -euo pipefail

if [[ ${1:-} != --existing-display ]]; then
    [[ $# == 4 ]] || exit 2
    exec xvfb-run -a -e /dev/stderr -s "-screen 0 1280x800x24 -nolisten tcp" "$0" --existing-display "$@"
fi
shift
[[ $# == 4 ]] || exit 2
supervisor=$(realpath "$1")
old=$(realpath "$2")
new=$(realpath "$3")
mkdir -p "$4"
out=$(realpath "$4")
scratch=$(mktemp -d)
pid=
win=
cleanup() {
    local status=$?
    if (( status != 0 )) && [[ -n $win ]]; then
        timeout 3s import -silent -window "$win" "$out/failure.png" 2>/dev/null || true
        xdotool key --window "$win" --clearmodifiers ctrl+q 2>/dev/null || true
    fi
    if (( status != 0 )) && [[ -d ${install:-} && -n ${case:-} ]]; then
        for trace in "$install"/*.trace; do
            [[ ! -f $trace ]] || cp -- "$trace" "$out/$case-$(basename -- "$trace")"
        done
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
    local label=$1 deadline=$((SECONDS + 30))
    shift
    until "$@"; do
        if (( SECONDS >= deadline )); then echo "Timed out: $label" >&2; return 1; fi
        sleep 0.1
    done
}

window() {
    win=$(xdotool search --onlyvisible --name '^MPEI GPUI Schedule$' | tail -n 1) && [[ -n $win ]]
}

rendered() {
    local width=${3:-800} height=${4:-740}
    timeout 4s import -silent -window "$win" "$scratch/frame.png" 2>/dev/null || return 1
    [[ $(identify -format '%wx%h' "$scratch/frame.png") == "${width}x${height}" ]] || return 1
    local actual
    actual=$(convert "$scratch/frame.png" -format '%[pixel:p{4,70}]' info:) || return 1
    [[ $actual == 'srgb(24,35,56)' ]] || return 1
    if [[ ${2:-} == offer || ${2:-} == offer-hover ]]; then
        local controls
        controls=$(convert "$scratch/frame.png" -format "%[pixel:p{$((width-136)),101}] %[pixel:p{$((width-99)),101}] %[pixel:p{$((width-56)),101}] %[pixel:p{$((width-1)),101}]" info:) || return 1
        local button='srgb(41,57,80)' hovered='srgb(65,88,121)' gap='srgb(24,35,56)' left middle right edge
        read -r left middle right edge <<< "$controls"
        [[ ($left == "$button" || $left == "$hovered") && $middle == "$gap" &&
            ($right == "$button" || $right == "$hovered") && $edge == "$gap" ]] || return 1
        [[ ${2:-} != offer-hover || $right == "$hovered" ]] || return 1
    elif [[ ${2:-} == declined ]]; then
        local gap
        gap=$(convert "$scratch/frame.png" -format '%[pixel:p{701,101}]' info:) || return 1
        [[ $gap == 'srgb(41,57,80)' ]] || return 1
    elif [[ ${2:-} == blocked ]]; then
        local notice
        notice=$(convert "$scratch/frame.png" -crop '650x25+16+65' +repage -format '%c' histogram:info:) || return 1
        [[ ${notice,,} == *'#ffd78c'* ]] || return 1
    fi
    cp "$scratch/frame.png" "$1"
}

focus() { xdotool windowfocus --sync "$win"; }
key() { xdotool key --clearmodifiers "$@"; }
choose() {
    xdotool mousemove --window "$win" "$1" "$2" click 1
    xdotool mousemove --window "$win" 2 2
}

start() {
    local case=$1
    shift
    log="$out/$case.log"
    "$supervisor" "$old" "$new" "$case" >"$log" 2>&1 &
    pid=$!
    until_observed "$case readiness" grep -Fq 'rehearsal-ready ' "$log"
    install=$(sed -n 's/^rehearsal-ready //p' "$log" | tail -n 1)
    [[ -d $install ]]
    old_trace="$install/old.trace"
    until_observed "$case native window" window
    focus
    until_observed "$case fixture bar paints" rendered "$out/$case-old.png"
}

close_case() {
    key ctrl+q
    wait "$pid"
    pid=
    win=
}

start bad-signature
key ctrl+u
until_observed "bad signature is rejected" grep -Fxq 'app-update rejected' "$old_trace"
[[ ! -e "$install/approval" ]]
cmp -s "$old" "$install/schedule-fixture.exe"
close_case
grep -Fxq 'unchanged 2026.12.07.1' "$log"

for case in signed fail-launch blocked-replacement; do
    start "$case"
    # Set a favorite and select the group through the real search editor. The
    # replacement must use the same profile, not return to first-run search.
    xdotool type 'TECT'
    until_observed "synthetic group search" grep -Fq '[ТЕСТ-01|ТЕСТ-02]' "$old_trace"
    key ctrl+d Return
    until_observed "source profile is selected" grep -Fq 'selected=ТЕСТ-01' "$old_trace"
    key ctrl+u
    until_observed "verified newer offer" grep -Fxq 'app-update offered 2026.12.07.2' "$old_trace"
    # A previous window can leave the pointer over an action in the next window.
    offer=offer
    if [[ $case == fail-launch ]]; then
        xdotool mousemove --window "$win" 745 108
        offer=offer-hover
    fi
    until_observed "signed offer screenshot" rendered "$out/$case-offer.png" "$offer"
    if [[ $case == signed ]]; then
        xdotool windowsize --sync "$win" 680 500
        until_observed "both choices fit the minimum viewport" rendered "$out/signed-minimum.png" offer 680 500
        xdotool windowsize --sync "$win" 800 740
        until_observed "offered controls survive restoring the view" rendered "$out/$case-offer.png" offer
    fi
    choose 665 108
    until_observed "decline event" grep -Fxq 'app-update declined' "$old_trace"
    until_observed "decline hides the offer controls" rendered "$out/$case-declined.png" declined
    [[ ! -e "$install/approval" ]]
    cmp -s "$old" "$install/schedule-fixture.exe"
    key ctrl+u
    until_observed "explicit re-check after decline" bash -c '[[ $(grep -Fxc "app-update offered 2026.12.07.2" "$1") -eq 2 ]]' sh "$old_trace"
    until_observed "rechecked offer repainted" rendered "$out/$case-rechecked.png" offer
    choose 745 108
    if [[ $case == signed ]]; then
        until_observed "newer client launched" grep -Fxq 'installed 2026.12.07.2' "$log"
        trace="$install/new.trace"
        cmp -s "$new" "$install/schedule-fixture.exe"
    elif [[ $case == blocked-replacement ]]; then
        until_observed "previous client reopened after replacement denial" grep -Fxq 'blocked 2026.12.07.1' "$log"
        trace="$install/restored.trace"
        until_observed "old client reports the blocked update" grep -Fxq 'app-update replacement blocked' "$trace"
        cmp -s "$old" "$install/schedule-fixture.exe"
        [[ ! -e "$install/approval" && ! -e "$install/new.trace" ]]
        [[ $(grep -Fxc 'app-update window 2026.12.07.1' "$trace") == 1 ]]
    else
        until_observed "old client restored" grep -Fxq 'restored 2026.12.07.1' "$log"
        trace="$install/restored.trace"
        cmp -s "$old" "$install/schedule-fixture.exe"
    fi
    until_observed "new native window" window
    focus
    until_observed "profile survived client replacement" grep -Fq 'selected=ТЕСТ-01' "$trace"
    grep -Fq 'favorites=[ТЕСТ-01]' "$trace"
    paint=
    if [[ $case == blocked-replacement ]]; then paint=blocked; fi
    until_observed "restarted window paints the Schedule and required notice" rendered "$out/$case-restarted.png" "$paint"
    grep -Fxq 'old-exited 2026.12.07.1' "$log"
    close_case
done
printf 'Actual GPUI client: bad signature, consent, restart, rollback and blocked replacement passed.\n'
