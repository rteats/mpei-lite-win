#!/usr/bin/env bash
# Run only against the synthetic GPUI experiment. A fresh server is the default;
# --existing-display is for a dedicated virtual display created by the caller.
set -euo pipefail

usage() {
    echo "Usage: $0 [--schedule|--profile|--portable|--cache|--app-update|--wire|--wire-cache|--wire-progress] [--existing-display] /path/to/app /path/to/evidence" >&2
    exit 2
}

mode=()
title='MPEI GPUI Feasibility'
if [[ ${1:-} == --schedule || ${1:-} == --profile || ${1:-} == --portable || ${1:-} == --cache || ${1:-} == --app-update || ${1:-} == --wire || ${1:-} == --wire-cache || ${1:-} == --wire-progress ]]; then
    mode=("$1")
    title='MPEI GPUI Schedule'
    shift
fi
if [[ ${1:-} != --existing-display ]]; then
    [[ $# == 2 ]] || usage
    # The last X client can disconnect between probes and either app launch.
    # Keep this disposable server from resetting during those gaps.
    exec xvfb-run -a -e /dev/stderr -s "-screen 0 1280x800x24 -nolisten tcp -noreset" \
        "$0" "${mode[@]}" --existing-display "$@"
fi
shift
[[ $# == 2 && -x "$1" && -n ${DISPLAY:-} ]] || usage
app=$(realpath "$1")
mkdir -p "$2"
out=$(realpath "$2")
if (( ${#mode[@]} )); then
    rm -f -- "$out"/{schedule-*,last-frame-on-failure}.png
else
    rm -f -- "$out"/{01-initial,02-clicked,03-keyboard,04-resized,04-bars,05-bars-clicked,06-mail,07-schedule-return,08-mail-reverse,09-schedule-direct,10-mail-direct,11-bars-mouse,12-schedule-restored,13-resized,14-compact-again,last-frame-on-failure}.png
fi

if [[ ${mode[0]:-} == --schedule ]]; then
    command -v xclip >/dev/null || { echo "Missing command: xclip" >&2; exit 1; }
fi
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
profile_dir=
update_dir=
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
    if [[ -n $profile_dir ]]; then rm -rf -- "$profile_dir"; fi
    if [[ -n $update_dir ]]; then rm -rf -- "$update_dir"; fi
}
trap cleanup EXIT
export XDG_RUNTIME_DIR="$scratch/runtime" XDG_CACHE_HOME="$scratch/cache"
mkdir -m 700 "$XDG_RUNTIME_DIR" "$XDG_CACHE_HOME"
xdpyinfo >"$out/display.log"
vulkaninfo --summary >"$out/vulkan.log" 2>&1
grep -q -E 'deviceType + = PHYSICAL_DEVICE_TYPE_CPU' "$out/vulkan.log"
grep -q -E 'deviceName + = llvmpipe' "$out/vulkan.log"

export MPEI_GPUI_TRACE="$out/events.log"
unset MPEI_GPUI_PROFILE_DIR MPEI_GPUI_WEEK_SMOKE MPEI_GPUI_WIRE_CACHE_TEST MPEI_GPUI_WIRE_PROGRESS_CLOCK
if [[ ${mode[0]:-} == --wire-progress ]]; then
    export XDG_DATA_HOME="$scratch/public-profile" TZ=Pacific/Honolulu
    export MPEI_GPUI_WIRE_PROGRESS_CLOCK="$scratch/clock"
    date -u -d '2026-10-05 06:20:00' +%s >"$MPEI_GPUI_WIRE_PROGRESS_CLOCK"
fi
if [[ ${mode[0]:-} == --wire-cache ]]; then
    export XDG_DATA_HOME="$scratch/public-profile"
    export MPEI_GPUI_WIRE_CACHE_TEST=online
fi
if [[ ${mode[0]:-} == --profile || ${mode[0]:-} == --portable || ${mode[0]:-} == --cache ]]; then
    profile_dir=$(mktemp -d "${TMPDIR:-/tmp}/mpei-gpui-profile.XXXXXXXX")
    export MPEI_GPUI_PROFILE_DIR="$profile_dir"
fi
if [[ ${mode[0]:-} == --cache ]]; then
    timeout 6s "$app" --seed-week-cache >"$out/cache-seed.log" 2>&1
    export MPEI_GPUI_WEEK_SMOKE=fail-once
fi
portable_dir=
if [[ ${mode[0]:-} == --portable ]]; then
    portable_dir="$scratch/Проверка МЭИ"
    mkdir "$portable_dir"
    cp -- "$app" "$portable_dir/MPEI-Lite-GPUI"
    (cd "$portable_dir"; sha256sum MPEI-Lite-GPUI) >"$out/executable.sha256"
    [[ $(find "$portable_dir" -mindepth 1 -maxdepth 1 -printf '%f\n') == MPEI-Lite-GPUI ]]
fi
launch_app() {
    if [[ -n $portable_dir ]]; then
        (cd "$portable_dir"; PATH=/usr/bin:/bin exec ./MPEI-Lite-GPUI) >"$1" 2>&1 &
    elif [[ ${mode[0]:-} == --wire || ${mode[0]:-} == --wire-cache || ${mode[0]:-} == --wire-progress ]]; then
        "$app" --schedule-wire-test >"$1" 2>&1 &
    else
        "$app" >"$1" 2>&1 &
    fi
    pid=$!
}

rm -f -- "$out/linux-metrics.txt"
: >"$MPEI_GPUI_TRACE"
started_ms=$(date +%s%3N)
if [[ ${mode[0]:-} == --app-update ]]; then
    update_dir=$(mktemp -d "${TMPDIR:-/tmp}/mpei-schedule-rehearsal-XXXXXXXX")
    cp -- "$app" "$update_dir/schedule-fixture.exe"
    head -c 32 /dev/zero >"$update_dir/trusted-public-key"
    (cd "$update_dir"; exec ./schedule-fixture.exe --app-update-fixture) >"$out/app.log" 2>&1 &
    pid=$!
else
    launch_app "$out/app.log"
fi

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

record_first_frame() {
    local frame_ms=$(( $(date +%s%3N) - started_ms ))
    {
        printf 'release_binary_bytes=%s\n' "$(stat -c %s "$app")"
        printf 'launch_to_first_verified_frame_ms=%s\n' "$frame_ms"
        printf 'process_rss_at_first_frame_kib=%s\n' "$(ps -o rss= -p "$pid" | tr -d ' ')"
    } | tee "$out/linux-metrics.txt"
}

window() {
    local ids
    ids=$(xdotool search --onlyvisible --name "^$title\$") || return 1
    [[ $ids != *$'\n'* ]] || return 1
    wid=$ids
}
trace_line() {
    grep -Fxq "$1" "$MPEI_GPUI_TRACE"
}
trace_count() {
    [[ $(grep -Fxc "$1" "$MPEI_GPUI_TRACE") == "$2" ]]
}
latest_trace() {
    [[ $(grep "^$1" "$MPEI_GPUI_TRACE" | tail -n 1) == "$2" ]]
}
latest_tab() {
    [[ $(grep '^tab ' "$MPEI_GPUI_TRACE" | tail -n 1) == "$1" ]]
}
latest_render_is() {
    [[ $(grep '^render ' "$MPEI_GPUI_TRACE" | tail -n 1) == "render $1 $2" ]]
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
    local rgb=$1 badge=$2 active=$3 dest=$4 min_w=$5 min_h=$6
    local w h actual badge_actual index expected tab_actual
    timeout 5s import -silent -window "$wid" "$scratch/frame.png" 2>/dev/null || return 1
    read -r w h < <(identify -format '%w %h\n' "$scratch/frame.png") || return 1
    (( w >= min_w && h >= min_h )) || return 1
    actual=$(pixel "$scratch/frame.png" 65 235) || return 1
    badge_actual=$(pixel "$scratch/frame.png" "$((w - 43))" 49) || return 1
    [[ ${actual,,} == "$rgb" && ${badge_actual,,} == "$badge" ]] || return 1
    for index in 0 1 2; do
        expected=243650
        if [[ $index == "$active" ]]; then expected=597cbe; fi
        tab_actual=$(pixel "$scratch/frame.png" "$((248 + index * 100))" 130) || return 1
        [[ ${tab_actual,,} == "$expected" ]] || return 1
    done
    cp "$scratch/frame.png" "$out/$dest"
    printf 'Screenshot %s: %sx%s, indicator #%s, layout #%s, active tab %s\n' "$dest" "$w" "$h" "$actual" "$badge_actual" "$active"
}
wire_detail_painted() {
    timeout 5s import -silent -window "$wid" "$scratch/frame.png" 2>/dev/null || return 1
    # Probe the panel padding, not the lesson text shifted by an offline notice.
    [[ $(pixel "$scratch/frame.png" 20 640) == 182338 &&
       $(pixel "$scratch/frame.png" 778 640) == 182338 ]] || return 1
    cp "$scratch/frame.png" "$out/$1"
}

wire_cache_painted() {
    timeout 5s import -silent -window "$wid" "$scratch/frame.png" 2>/dev/null || return 1
    local lesson
    lesson=$(pixel "$scratch/frame.png" 178 228) || return 1
    [[ ${lesson,,} == 243b55 ]] || return 1
    if [[ $1 == *checking* ]]; then
        ! trace_line 'public-week 701 2026-10-05 error' || return 1
    else
        local retry_button
        retry_button=$(pixel "$scratch/frame.png" 385 151) || return 1
        [[ ${retry_button,,} == 293950 || ${retry_button,,} == 415879 ]] || return 1
    fi
    cp "$scratch/frame.png" "$out/$1"
}

wire_retry_detail_painted() {
    wire_detail_painted "$1" || return 1
    local retry
    retry=$(pixel "$out/$1" 385 151) || return 1
    [[ ${retry,,} == 293950 || ${retry,,} == 415879 ]]
}

wire_upcoming_painted() {
    wire_detail_painted schedule-wire-cache-upcoming-checking.png &&
        ! trace_line 'public-week 701 2026-10-12 error'
}

wait_for "visible GPUI window" window
timeout 5s xdotool windowfocus --sync "$wid"
if (( ${#mode[@]} )); then
    # shellcheck source=./smoke-schedule-x11.sh
    source "$(dirname -- "$0")/smoke-schedule-x11.sh"
    if [[ ${mode[0]} == --profile ]]; then
        source "$(dirname -- "$0")/smoke-profile-x11.sh"
        run_profile_scenario
    elif [[ ${mode[0]} == --portable ]]; then
        source "$(dirname -- "$0")/smoke-profile-x11.sh"
        run_portable_scenario
    elif [[ ${mode[0]} == --app-update ]]; then
        xdotool key --clearmodifiers ctrl+u
        wait_for "the actual Schedule window checks for an update" trace_line 'app-update checking'
        wait_for "an empty isolated inbox never produces an offer" trace_line 'app-update no offer'
        timeout 5s import -silent -window "$wid" "$out/schedule-app-update.png"
        xdotool key --clearmodifiers ctrl+q
        wait "$pid"
        pid=
    elif [[ ${mode[0]} == --cache ]]; then
        source "$(dirname -- "$0")/smoke-cache-x11.sh"
        run_cache_scenario
    elif [[ ${mode[0]} == --wire-progress ]]; then
        progress_pixels() {
            local min=$1 max=$2 dest=$3 count
            timeout 5s import -silent -window "$wid" "$scratch/frame.png" 2>/dev/null || return 1
            count=$(convert "$scratch/frame.png" -alpha off -colorspace sRGB -depth 8 \
                -format %c histogram:info: | awk '/#54CCAA / {count += $1} END {print count+0}') || return 1
            (( min <= count && count <= max )) || return 1
            cp "$scratch/frame.png" "$out/$dest"
        }
        progress_clock() {
            date -u -d "$1" +%s >"$scratch/next-clock"
            mv "$scratch/next-clock" "$MPEI_GPUI_WIRE_PROGRESS_CLOCK"
        }
        wait_for "Schedule window" render_at_least 680 500
        xdotool type --clearmodifiers '01'
        wait_for "synthetic group search" trace_line 'completion all true "01"'
        xdotool key --clearmodifiers Return
        wait_for "Moscow week" trace_line 'public-week 701 2026-10-05 ready'
        wait_for "no filled progress at class start" progress_pixels 0 0 schedule-progress-start.png
        progress_clock '2026-10-05 06:43:45'
        wait_for "quarter progress without user input" progress_pixels 60 100 schedule-progress-quarter.png
        progress_clock '2026-10-05 07:31:15'
        wait_for "three-quarter progress without user input" progress_pixels 200 300 schedule-progress-active.png
        xdotool key --clearmodifiers Down Return
        wait_for "open subject details" trace_line 'state schedule 2026-10-05 1:09:20 Учебная математика'
        progress_clock '2026-10-05 07:55:00'
        wait_for "elapsed progress clears while details stay visible" progress_pixels 0 0 schedule-progress-ended.png
        wait_for "selected lesson stays open" wire_detail_painted schedule-progress-details.png
        trace_count 'public-week loading 701 2026-10-05' 1
        xdotool key --clearmodifiers ctrl+r
        wait_for "unchanged timetable refresh completes" trace_count 'public-week 701 2026-10-05 ready' 2
        wait_for "unchanged refresh keeps the selected lesson open" latest_trace 'state ' 'state schedule 2026-10-05 1:09:20 Учебная математика'
        wait_for "open details after unchanged refresh are painted" wire_detail_painted schedule-progress-after-refresh.png
        trace_count 'public-week loading 701 2026-10-05' 2
        progress_clock '2026-10-05 08:10:00'
        xdotool key --clearmodifiers ctrl+r
        wait_for "refresh inserts an earlier class" trace_count 'public-week 701 2026-10-05 ready' 3
        wait_for "row insertion keeps the same lesson open" latest_trace 'state ' 'state schedule 2026-10-05 1:09:20 Учебная математика'
        wait_for "new earlier row and remapped selected lesson paint together" schedule_frame wire-after-row-shift 800 740 \
            65x32+115+185@243b55 65x32+115+233@245d67 20,648,182338
        trace_count 'public-week loading 701 2026-10-05' 3
        xdotool key --clearmodifiers ctrl+q
        wait "$pid"
        pid=
    elif [[ ${mode[0]} == --wire-cache ]]; then
        wait_for "Schedule window" render_at_least 680 500
        xdotool type --clearmodifiers '01'
        wait_for "the replayed group search" trace_line 'completion all true "01"'
        xdotool key --clearmodifiers Return
        wait_for "a successfully downloaded week" trace_line 'public-week 701 2026-10-05 ready'
        xdotool key --clearmodifiers Down Return
        wait_for "open subject details" trace_line 'state schedule 2026-10-05 1:09:20 Учебная математика'
        xdotool key --clearmodifiers F2
        wait_for "subject opens its alias editor" trace_line 'subject-alias editing "Учебная математика"'
        xdotool type --clearmodifiers 'Math'
        xdotool key --clearmodifiers Return
        wait_for "subject alias was saved" trace_line 'subject-alias saved "Учебная математика" Some("Math")'
        wait_for "grid and official lesson details repaint together" wire_detail_painted schedule-wire-subject-alias.png
        xdotool mousemove --window "$wid" 610 548 click 1
        wait_for "details button reopens the editor" trace_line 'subject-alias value "Math"'
        xdotool key --clearmodifiers ctrl+a
        xdotool type --clearmodifiers 'Pending'
        xdotool key --clearmodifiers Escape
        wait_for "cancel returns to lesson details" wire_detail_painted schedule-wire-subject-alias-cancelled.png
        xdotool key --clearmodifiers F2
        wait_for "cancel kept the saved name" trace_count 'subject-alias value "Math"' 2
        xdotool key --clearmodifiers ctrl+a
        xdotool type --clearmodifiers 'Math Lab'
        xdotool key --clearmodifiers Return
        wait_for "saved name can be changed" trace_line 'subject-alias saved "Учебная математика" Some("Math Lab")'
        xdotool key --clearmodifiers --repeat 2 ctrl+r
        wait_for "manual refresh completes on the open week" trace_count 'public-week 701 2026-10-05 ready' 2
        if ! trace_count 'public-week loading 701 2026-10-05' 2; then
            echo "Repeated refresh started more than one request" >&2
            exit 1
        fi
        xdotool key --clearmodifiers Page_Down
        wait_for "a successfully downloaded upcoming week" trace_line 'public-week 701 2026-10-12 ready'
        xdotool key --clearmodifiers Home Page_Up
        wait_for "a successfully downloaded historical week" trace_line 'public-week 701 2026-09-28 ready'
        xdotool key --clearmodifiers ctrl+q
        wait "$pid"
        pid=
        : >"$MPEI_GPUI_TRACE"
        export MPEI_GPUI_WIRE_CACHE_TEST=offline
        launch_app "$out/offline-app.log"
        wait_for "reopened Schedule window" window
        timeout 5s xdotool windowfocus --sync "$wid"
        wait_for "cached week while checking" trace_line 'public-week 701 2026-10-05 cache'
        wait_for "cached lessons painted before refresh ends" wire_cache_painted schedule-wire-cache-checking.png
        wait_for "failed refresh on restart" trace_line 'public-week 701 2026-10-05 error'
        wait_for "cached lessons and Retry painted" wire_cache_painted schedule-wire-cache-offline.png
        xdotool key --clearmodifiers Down Return
        wait_for "cached lesson can still open" trace_line 'state schedule 2026-10-05 1:09:20 Учебная математика'
        wait_for "restored alias and official details paint offline" wire_detail_painted schedule-wire-subject-alias-offline.png
        xdotool key --clearmodifiers F2
        wait_for "saved alias survives restarting offline" trace_line 'subject-alias value "Math Lab"'
        xdotool key --clearmodifiers ctrl+a BackSpace Return
        wait_for "clearing alias restores ordinary display" trace_line 'subject-alias saved "Учебная математика" None'
        wait_for "restored ordinary subject name paints" wire_detail_painted schedule-wire-subject-alias-cleared.png
        xdotool mousemove --window "$wid" 345 158 click 1
        wait_for "retry gets the fresh week" trace_line 'public-week 701 2026-10-05 ready'
        xdotool key --clearmodifiers Down Return
        wait_for "fresh lesson replaced the cached one" trace_line 'state schedule 2026-10-05 1:09:20 Учебная алгебра'
        timeout 5s import -silent -window "$wid" "$out/schedule-wire-cache-retried.png"
        xdotool key --clearmodifiers Page_Up
        wait_for "historical week reopened from disk" trace_line 'public-week 701 2026-09-28 cache'
        xdotool key --clearmodifiers Down Return
        wait_for "cached historical lesson opens" trace_line 'state schedule 2026-09-28 1:09:20 Учебная история'
        wait_for "historical lesson details are painted" wire_detail_painted schedule-wire-cache-historical.png
        if trace_line 'public-week 701 2026-09-28 error'; then
            echo "Historical cache hit alone unexpectedly contacted the service" >&2
            exit 1
        fi
        xdotool mousemove --window "$wid" 610 125 click 1
        wait_for "explicit refresh checks the historical week" trace_count 'public-week loading 701 2026-09-28' 2
        wait_for "historical refresh reports the outage" trace_line 'public-week 701 2026-09-28 error'
        wait_for "lesson survives failed manual refresh" wire_retry_detail_painted schedule-wire-cache-manual-error.png
        xdotool key --clearmodifiers ctrl+r
        wait_for "Ctrl+R checks the open week again" trace_count 'public-week 701 2026-09-28 error' 2
        xdotool key --clearmodifiers Page_Up
        wait_for "a never-viewed week still requests its timetable" trace_line 'public-week 701 2026-09-21 error'
        if trace_line 'public-week 701 2026-09-21 cache'; then
            echo "Unexpected response or substituted cache for historical week" >&2
            exit 1
        fi
        xdotool key --clearmodifiers Home Page_Down
        wait_for "upcoming timetable reopened from disk" trace_line 'public-week 701 2026-10-12 cache'
        xdotool key --clearmodifiers Down Return
        wait_for "saved upcoming lesson opens" trace_line 'state schedule 2026-10-12 1:11:10 Учебная физика'
        wait_for "upcoming lesson painted while the refresh is pending" wire_upcoming_painted
        wait_for "upcoming refresh reports the outage" trace_line 'public-week 701 2026-10-12 error'
        wait_for "failed refresh leaves the lesson and Retry visible" wire_retry_detail_painted schedule-wire-cache-upcoming-error.png
        xdotool key --clearmodifiers ctrl+q
        wait "$pid"
        pid=
    elif [[ ${mode[0]} == --wire ]]; then
        wait_for "initial Schedule window" render_at_least 680 500
        xdotool type --clearmodifiers '01'
        wait_for "the replayed group search" trace_line 'completion all true "01"'
        xdotool key --clearmodifiers Return
        wait_for "the current week" trace_line 'public-week 701 2026-10-05 ready'
        xdotool key --clearmodifiers Down Return
        wait_for "the current week's lesson" trace_line 'state schedule 2026-10-05 1:09:20 Учебная математика'
        wait_for "painted current week details" wire_detail_painted schedule-wire-current.png
        xdotool mousemove --window "$wid" 749 94 click 1
        wait_for "the next week" trace_line 'public-week 701 2026-10-12 ready'
        xdotool key --clearmodifiers Down Return
        wait_for "the next week's lesson" trace_line 'state schedule 2026-10-12 1:11:10 Учебная физика'
        wait_for "painted next week details" wire_detail_painted schedule-wire-next.png
        xdotool key --clearmodifiers Home
        wait_for "the deliberately delayed request" trace_count 'public-week loading 701 2026-10-05' 2
        xdotool key --clearmodifiers Page_Down
        wait_for "discarding the displaced reply" trace_line 'public-week stale'
        trace_count 'public-week 701 2026-10-05 ready' 1
        trace_count 'public-week 701 2026-10-12 ready' 2
        xdotool mousemove --window "$wid" 655 94 click 1
        wait_for "Today returns to the current Moscow week" trace_count 'public-week 701 2026-10-05 ready' 2
        xdotool key --clearmodifiers Down Return
        wait_for "Today keeps the selected group" trace_count 'state schedule 2026-10-05 1:09:20 Учебная математика' 2
        wait_for "painted Today action" wire_detail_painted schedule-wire-today.png
        xdotool key --clearmodifiers Page_Down
        wait_for "returning to the upcoming week" trace_count 'public-week 701 2026-10-12 ready' 3
        xdotool key --clearmodifiers Down Return
        wait_for "painted upcoming lesson room" wire_detail_painted schedule-wire-room-before.png
        xdotool key --clearmodifiers Tab Return
        wait_for "lesson room opens room-filtered search" trace_line 'search schedule open auditorium searching "Т-206" []'
        wait_for "room search returns a typed result" trace_line 'search schedule open auditorium ready "Т-206" [Т-206]'
        trace_count 'public-week loading 703 2026-10-12' 0
        timeout 5s import -silent -window "$wid" "$out/schedule-wire-room-search.png"
        xdotool key --clearmodifiers Escape
        wait_for "cancelling search returns to the same lesson" latest_trace 'state ' 'state schedule 2026-10-12 1:11:10 Учебная физика'
        wait_for "cancel closes room search" latest_trace 'search ' 'search schedule closed auditorium ready "Т-206" [Т-206]'
        wait_for "painted originating lesson after cancel" wire_detail_painted schedule-wire-room-cancelled.png
        xdotool key --clearmodifiers ctrl+f
        wait_for "ordinary search restores the original group query after cancelling a room search" latest_trace 'search ' 'search schedule open all ready "01" [УЧЕБНАЯ-01|УЧЕБНАЯ-02]'
        wait_for "restored group search and All filter are visible" schedule_frame wire-search-restored 800 740 \
            100,139,182338 65,191,365782 100,266,245d67
        xdotool key --clearmodifiers Escape
        wait_for "closing restored search leaves the same lesson" latest_trace 'state ' 'state schedule 2026-10-12 1:11:10 Учебная физика'
        xdotool mousemove --window "$wid" 100 633 click 1
        wait_for "room action opens search by mouse" latest_trace 'search ' 'search schedule open auditorium ready "Т-206" [Т-206]'
        trace_count 'public-week loading 703 2026-10-12' 0
        xdotool key --clearmodifiers Return
        wait_for "selected room opens its timetable on the originating week" trace_line 'public-week 703 2026-10-12 ready'
        xdotool key --clearmodifiers Down Return
        wait_for "room lessons appear on the originating week" trace_line 'state schedule 2026-10-12 1:13:45 Учебные измерения'
        wait_for "painted room timetable details" wire_detail_painted schedule-wire-room-destination.png
        xdotool key --clearmodifiers ctrl+f
        wait_for "ordinary search restores the original query after selecting a room" latest_trace 'search ' 'search schedule open all ready "01" [УЧЕБНАЯ-01|УЧЕБНАЯ-02]'
        schedule_click 335 197
        printf '%s' 'Т-206' | xclip -selection clipboard -in -target UTF8_STRING
        xdotool key --clearmodifiers ctrl+a ctrl+v
        wait_for "ordinary search finds the room explicitly" latest_trace 'search ' 'search schedule open auditorium ready "Т-206" [Т-206]'
        xdotool key --clearmodifiers Return
        wait_for "ordinary room search uses the current week" trace_line 'public-week 703 2026-10-05 ready'
        xdotool key --clearmodifiers ctrl+f
        wait_for "ordinary search is open before restoring the group" latest_trace 'search ' 'search schedule open auditorium ready "Т-206" [Т-206]'
        xdotool mousemove --window "$wid" 130 200 click 1
        xdotool key --clearmodifiers ctrl+a
        xdotool type --clearmodifiers '01'
        wait_for "ordinary group search is restored" latest_trace 'search ' 'search schedule open group ready "01" [УЧЕБНАЯ-01|УЧЕБНАЯ-02]'
        xdotool key --clearmodifiers Return
        wait_for "the original group reopens" trace_count 'public-week 701 2026-10-05 ready' 3
        xdotool key --clearmodifiers Page_Down
        wait_for "the original group returns to its upcoming week" trace_count 'public-week 701 2026-10-12 ready' 4
        xdotool key --clearmodifiers Down Return
        wait_for "painted upcoming lesson lecturer" wire_detail_painted schedule-wire-lecturer-before.png
        xdotool key --clearmodifiers Tab Tab Return
        wait_for "lesson lecturer opens lecturer-filtered search" trace_line 'search schedule open lecturer searching "Учебный преподаватель 96" []'
        wait_for "typed lecturer result appears" trace_line 'search schedule open lecturer ready "Учебный преподаватель 96" [Учебный преподаватель 96]'
        trace_count 'public-week loading 704 2026-10-12' 0
        timeout 5s import -silent -window "$wid" "$out/schedule-wire-lecturer-search.png"
        xdotool key --clearmodifiers Escape
        wait_for "cancelling lecturer search returns to the same lesson" latest_trace 'state ' 'state schedule 2026-10-12 1:11:10 Учебная физика'
        wait_for "lecturer search has closed" latest_trace 'search ' 'search schedule closed lecturer ready "Учебный преподаватель 96" [Учебный преподаватель 96]'
        wait_for "painted originating lesson after lecturer cancel" wire_detail_painted schedule-wire-lecturer-cancelled.png
        xdotool mousemove --window "$wid" 480 633 click 1
        wait_for "the mouse starts a delayed lecturer lookup" trace_count 'dispatch lecturer "Учебный преподаватель 96"' 2
        xdotool key --clearmodifiers Escape ctrl+f
        wait_for "ordinary group search settles while the lecturer request is pending" latest_trace 'search ' 'search schedule open group ready "01" [УЧЕБНАЯ-01|УЧЕБНАЯ-02]'
        wait_for "the delayed shortcut reply is rejected" trace_line 'completion lecturer false "Учебный преподаватель 96"'
        latest_trace 'search ' 'search schedule open group ready "01" [УЧЕБНАЯ-01|УЧЕБНАЯ-02]'
        xdotool key --clearmodifiers Escape
        wait_for "return to the originating lesson" wire_detail_painted schedule-wire-lecturer-cancelled.png
        xdotool mousemove --window "$wid" 480 633 click 1
        wait_for "lecturer action opens search by mouse" latest_trace 'search ' 'search schedule open lecturer ready "Учебный преподаватель 96" [Учебный преподаватель 96]'
        trace_count 'public-week loading 704 2026-10-12' 0
        xdotool key --clearmodifiers Return
        wait_for "selected lecturer opens the originating week" trace_line 'public-week 704 2026-10-12 ready'
        xdotool key --clearmodifiers Down Return
        wait_for "lecturer lesson appears on the originating week" trace_line 'state schedule 2026-10-12 1:15:35 Учебная оптика'
        wait_for "lecturer timetable paints its lesson" wire_detail_painted schedule-wire-lecturer-destination.png
        xdotool key --clearmodifiers ctrl+f
        wait_for "ordinary search restores the explicit group filter after selecting a lecturer" latest_trace 'search ' 'search schedule open group ready "01" [УЧЕБНАЯ-01|УЧЕБНАЯ-02]'
        wait_for "restored group results and Groups filter are visible" schedule_frame wire-group-filter-restored 800 740 \
            100,139,182338 110,191,365782 100,266,245d67
        xdotool key --clearmodifiers Return
        wait_for "the group reopens before the short-window test" trace_count 'public-week 701 2026-10-05 ready' 4
        xdotool windowsize --sync "$wid" 1120 740
        wait_for "wide viewport before opening the lesson" schedule_render '1120 740 wide'
        xdotool key --clearmodifiers Down Return
        wait_for "open the lesson before resizing" latest_trace 'state ' 'state schedule 2026-10-05 1:09:20 Учебная математика'
        xdotool windowsize --sync "$wid" 680 500
        wait_for "the open lesson survives resizing to a short window" schedule_render '680 500 compact'
        wait_for "the same open lesson remains visible after resizing" schedule_frame wire-resized-open-lesson 680 500 \
            600,465,182338 230x92+24+385@e9eff8
        xdotool key --clearmodifiers Escape
        wait_for "Escape still restores the highlighted slot after resizing" schedule_frame wire-resized-closed-lesson 680 500 \
            130,80,293950 640,85,293950 70x38+96+179@245d67
        xdotool windowsize --sync "$wid" 800 740
        wait_for "restore the default viewport" schedule_render '800 740 compact'
        xdotool windowsize --sync "$wid" 680 500
        wait_for "supported minimum viewport" schedule_render '680 500 compact'
        wait_for "resizing with details closed keeps the slot visible" schedule_frame wire-resized-closed-again 680 500 \
            130,80,293950 640,85,293950 70x38+96+179@245d67
        xdotool key --clearmodifiers Down Return
        wait_for "Enter opens the short-window lesson" latest_trace 'state ' 'state schedule 2026-10-05 1:09:20 Учебная математика'
        wait_for "opened lesson panel is visible in the short window" schedule_frame wire-short-lesson 680 500 \
            600,465,182338 230x92+24+385@e9eff8
        xdotool key --clearmodifiers Escape
        wait_for "Escape leaves the same slot selected" latest_trace 'state ' 'state schedule 2026-10-05 1:09:20 closed'
        wait_for "Escape restores the same visible date and next-week controls" schedule_frame wire-short-slot 680 500 \
            130,80,293950 640,85,293950 70x38+96+179@245d67
        schedule_click 145 185
        wait_for "clicking the same slot shows the lesson panel" latest_trace 'state ' 'state schedule 2026-10-05 1:09:20 Учебная математика'
        wait_for "mouse-opened lesson panel is visible" schedule_frame wire-short-mouse 680 500 \
            600,465,182338 230x92+24+385@e9eff8
        schedule_click 610 366
        wait_for "Close leaves the same slot selected" latest_trace 'state ' 'state schedule 2026-10-05 1:09:20 closed'
        wait_for "Close restores the same visible date and next-week controls" schedule_frame wire-short-button-closed 680 500 \
            130,80,293950 640,85,293950 70x38+96+179@245d67
        xdotool key --clearmodifiers ctrl+q
        wait "$pid"
        pid=
    else
        xdotool key --clearmodifiers ctrl+u
        run_schedule_scenario
        if grep -q '^app-update ' "$MPEI_GPUI_TRACE"; then
            echo "Ordinary Schedule launch exposed fixture update controls." >&2
            exit 1
        fi
    fi
    exit 0
fi
wait_for "initial UI render" render_at_least 560 360
wait_for "initial indicator pixels" painted 4260b8 3b4b6a 0 01-initial.png 560 360
record_first_frame

xdotool mousemove --window "$wid" 110 112 click 1
wait_for "native mouse click" trace_line 'click 1'
wait_for "click indicator pixels" painted 197557 3b4b6a 0 02-clicked.png 560 360

xdotool key --clearmodifiers k
wait_for "native keyboard input" trace_line 'key k'
wait_for "keyboard indicator pixels" painted ae5e19 3b4b6a 0 03-keyboard.png 560 360

# Use only OS input and rendered pixels at the already-agreed UI seam.
# Each selection must show the expected active tab AND the isolated tab state.
xdotool key --clearmodifiers ctrl+2
wait_for "Ctrl+2 selects BARS" latest_tab 'tab bars clicks 0 keys -'
wait_for "BARS starts empty" painted 4260b8 3b4b6a 1 04-bars.png 560 360

xdotool mousemove --window "$wid" 110 112 click 1
wait_for "second independent click" trace_count 'click 1' 2
wait_for "BARS counter changes" painted 197557 3b4b6a 1 05-bars-clicked.png 560 360

xdotool key --clearmodifiers ctrl+Tab
wait_for "Ctrl+Tab selects Mail" latest_tab 'tab mail clicks 0 keys -'
wait_for "Mail starts empty" painted 4260b8 3b4b6a 2 06-mail.png 560 360

xdotool key --clearmodifiers ctrl+Tab
wait_for "Ctrl+Tab wraps to Schedule" latest_tab 'tab schedule clicks 1 keys k'
wait_for "Schedule state restored" painted ae5e19 3b4b6a 0 07-schedule-return.png 560 360

xdotool key --clearmodifiers ctrl+shift+Tab
wait_for "Ctrl+Shift+Tab wraps to Mail" latest_tab 'tab mail clicks 0 keys -'
wait_for "Mail selected in reverse" painted 4260b8 3b4b6a 2 08-mail-reverse.png 560 360

xdotool key --clearmodifiers ctrl+1
wait_for "Ctrl+1 selects Schedule" latest_tab 'tab schedule clicks 1 keys k'
wait_for "Schedule direct selection" painted ae5e19 3b4b6a 0 09-schedule-direct.png 560 360

xdotool key --clearmodifiers ctrl+3
wait_for "Ctrl+3 selects Mail" latest_tab 'tab mail clicks 0 keys -'
wait_for "Mail direct selection" painted 4260b8 3b4b6a 2 10-mail-direct.png 560 360

xdotool mousemove --window "$wid" 387 112 click 1
wait_for "Mouse selects BARS" latest_tab 'tab bars clicks 1 keys -'
wait_for "BARS state restored" painted 197557 3b4b6a 1 11-bars-mouse.png 560 360

xdotool key --clearmodifiers ctrl+1
wait_for "Return to Schedule" latest_tab 'tab schedule clicks 1 keys k'
wait_for "Schedule before resize" painted ae5e19 3b4b6a 0 12-schedule-restored.png 560 360

timeout 5s xdotool windowsize --sync "$wid" 800 520
wait_for "resized UI render" latest_render_is 800 520
wait_for "resized window pixels" painted ae5e19 76ad64 0 13-resized.png 800 520

timeout 5s xdotool windowsize --sync "$wid" 560 360
wait_for "compact UI render again" latest_render_is 560 360
wait_for "compact layout restores state" painted ae5e19 3b4b6a 0 14-compact-again.png 560 360

xdotool key --clearmodifiers Escape
closed() { ! kill -0 "$pid" 2>/dev/null; }
wait_for "normal window shutdown" closed
wait "$pid"
pid=
printf 'Linux GPUI X11 smoke passed (software Vulkan, tab shortcuts, state retention, reversible resize, screenshots).\n'
