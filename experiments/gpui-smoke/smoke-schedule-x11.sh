# Sourced by smoke-linux.sh after setting up the authenticated virtual display.
# Use native input and check both the presented frame and synthetic state.
schedule_state() {
    [[ $(grep '^state ' "$MPEI_GPUI_TRACE" | tail -n 1) == "state $1" ]]
}

schedule_render() {
    [[ $(grep '^render ' "$MPEI_GPUI_TRACE" | tail -n 1) == "render $1" ]]
}

schedule_click() {
    xdotool mousemove --window "$wid" "$1" "$2" click 1
    # Avoid sampling hover fills or leaving a hovered control in evidence.
    xdotool mousemove --window "$wid" 2 2
}

schedule_frame() {
    local label=$1 width=$2 height=$3 x y expected actual resolution
    shift 3
    timeout 5s import -silent -window "$wid" "$scratch/frame.png" 2>/dev/null || return 1
    resolution=$(identify -format '%wx%h' "$scratch/frame.png") || return 1
    [[ $resolution == "${width}x${height}" ]] || return 1
    for sample; do
        IFS=, read -r x y expected <<<"$sample"
        actual=$(pixel "$scratch/frame.png" "$x" "$y") || return 1
        [[ ${actual,,} == "$expected" ]] || return 1
    done
    cp "$scratch/frame.png" "$out/schedule-$label.png"
    printf 'Timetable screenshot %s: %s, %s independent color samples\n' "$label" "$resolution" "$#"
}

run_schedule_scenario() {
    local current=2026-10-05 next=2026-10-12 previous=2026-09-28
    wait_for "compact layout" schedule_render '800 740 compact'
    wait_for "fixed Moscow week" schedule_state "schedule $current none closed"
    # Pixel coordinates are in the client. Check the visible late, off-slot
    # and Sunday cells, empty center grid, and the current-day column header.
    wait_for "weekly grid and current day pixels" schedule_frame 01-initial 800 740 \
        96,171,264664 96,218,243b55 777,266,243b55 420,315,101827 186,555,243b55
    record_first_frame

    timeout 5s xdotool windowsize --sync "$wid" 680 500
    wait_for "minimum viewport" schedule_render '680 500 compact'
    wait_for "late lesson not yet visible at minimum height" schedule_frame 12-min-before 680 500 \
        164,493,101827 164,216,243b55
    xdotool key --clearmodifiers Down
    wait_for "first occupied slot selected" schedule_state "schedule $current 1:09:05 closed"
    xdotool key --clearmodifiers Down
    wait_for "off-screen 20:30 slot selected" schedule_state "schedule $current 1:20:30 closed"
    wait_for "20:30 highlight scrolled fully into view" schedule_frame 13-min-revealed 680 500 \
        96,456,245d67 164,493,245d67
    timeout 5s xdotool windowsize --sync "$wid" 800 740
    wait_for "default compact viewport restored" schedule_render '800 740 compact'
    wait_for "late selection retained when enlarging" schedule_frame 14-min-return 800 740 \
        186,555,245d67 777,266,243b55

    schedule_click 745 94
    wait_for "mouse advances week" schedule_state "schedule $next none closed"
    wait_for "next week's different grid and no current-day highlight" schedule_frame 02-next 800 740 \
        96,171,182338 96,218,101827 96,266,243b55
    xdotool key --clearmodifiers Page_Up
    wait_for "Page Up returns to the current week" schedule_state "schedule $current none closed"
    xdotool key --clearmodifiers Page_Up
    wait_for "keyboard reaches previous week" schedule_state "schedule $previous none closed"
    wait_for "previous week's grid pixels" schedule_frame 03-previous 800 740 \
        96,171,182338 96,218,243b55 96,266,101827
    schedule_click 658 94
    wait_for "Today returns to the fixed week" schedule_state "schedule $current none closed"

    schedule_click 125 181
    wait_for "off-slot detail opens" schedule_state "schedule $current 1:09:05 Вне сетки"
    wait_for "off-slot selection and detail panel pixels" schedule_frame 04-off-slot 800 740 \
        96,218,245d67 24,603,182338

    xdotool key --clearmodifiers Down
    wait_for "Down selects the late lesson period" schedule_state "schedule $current 1:20:30 closed"
    xdotool key --clearmodifiers Return
    wait_for "keyboard selects the late multi-lesson slot" schedule_state "schedule $current 1:20:30 list:2 active:1"
    wait_for "multi-lesson slot and list pixels" schedule_frame 05-slot-list 800 740 \
        186,555,245d67 24,603,182338
    schedule_click 132 697
    wait_for "second lesson is independently accessible" schedule_state "schedule $current 1:20:30 Эксперимент"
    # The frame must show the compact panel ending above the bottom edge.
    # This caught the groups line being clipped after opening the second lesson.
    wait_for "second lesson details fit in the compact client" schedule_frame 06-lesson 800 740 \
        186,555,245d67 24,603,182338 24,738,101827

    xdotool key --clearmodifiers ctrl+2
    wait_for "Ctrl+2 selects the BARS placeholder" schedule_state "bars $current 1:20:30 Эксперимент"
    wait_for "BARS active and timetable hidden" schedule_frame 07-bars 800 740 \
        580,35,365782 186,555,101827
    xdotool key --clearmodifiers ctrl+Tab
    wait_for "Ctrl+Tab selects Mail" schedule_state "mail $current 1:20:30 Эксперимент"
    wait_for "Mail active and timetable hidden" schedule_frame 08-mail 800 740 \
        690,35,365782 186,555,101827
    xdotool key --clearmodifiers ctrl+Tab
    wait_for "Ctrl+Tab restores Schedule and its open lesson" schedule_state "schedule $current 1:20:30 Эксперимент"
    wait_for "grid selection and detail return" schedule_frame 09-restored 800 740 \
        476,35,365782 186,555,245d67 24,603,182338

    timeout 5s xdotool windowmove "$wid" 12 12
    timeout 5s xdotool windowsize --sync "$wid" 1120 740
    wait_for "wide layout" schedule_render '1120 740 wide'
    wait_for "wide sidebar and preserved cell" schedule_frame 10-wide 1120 740 \
        186,555,245d67 852,134,182338 24,603,101827
    timeout 5s xdotool windowsize --sync "$wid" 800 740
    wait_for "compact layout restored" schedule_render '800 740 compact'
    wait_for "compact detail returns below the grid" schedule_frame 11-compact 800 740 \
        186,555,245d67 24,603,182338 24,738,101827
    # State alone is not enough: the restored compact client must show the
    # very same details and selected cell, not a stale or blank panel.
    local lesson_frame
    lesson_frame=$(convert "$out/schedule-06-lesson.png" -format '%#' info:)
    [[ $(convert "$out/schedule-09-restored.png" -format '%#' info:) == "$lesson_frame" ]]
    [[ $(convert "$out/schedule-11-compact.png" -format '%#' info:) == "$lesson_frame" ]]
    xdotool key --clearmodifiers Escape
    wait_for "Esc restores the second lesson in the group" schedule_state "schedule $current 1:20:30 list:2 active:2"
    wait_for "second lesson is highlighted, not the first" schedule_frame 15-group-restored 800 740 \
        750,655,293950 750,693,245d67
    xdotool key --clearmodifiers Return
    wait_for "Enter reopens the restored second lesson" schedule_state "schedule $current 1:20:30 Эксперимент"
    wait_for "reopened detail is visible" schedule_frame 16-group-reopened 800 740 \
        186,555,245d67 24,603,182338 24,738,101827
    xdotool key --clearmodifiers ctrl+q
    closed() { ! kill -0 "$pid" 2>/dev/null; }
    wait_for "normal window shutdown" closed
    wait "$pid"
    pid=
    printf 'Linux GPUI Schedule passed (real X11 input, fixture weeks, details, tab state, resize and screenshots).\n'
}
