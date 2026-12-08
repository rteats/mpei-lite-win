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

# Text pixels vary with fonts, hinting and the renderer. Require actual ink in
# each control's region, not a particular glyph coordinate. The threshold
# also keeps a stale or mostly unpainted region from passing.
schedule_frame_region() {
    local frame=$1 geometry=$2 color=$3
    convert "$frame" -crop "$geometry" -format %c histogram:info: |
        awk -v color="#${color^^}" 'toupper($3) == color { n += $1 + 0 } END { exit !(n >= 30) }'
}

schedule_frame() {
    local label=$1 width=$2 height=$3 x y expected actual resolution
    shift 3
    timeout 5s import -silent -window "$wid" "$scratch/frame.png" 2>/dev/null || return 1
    resolution=$(identify -format '%wx%h' "$scratch/frame.png") || return 1
    [[ $resolution == "${width}x${height}" ]] || return 1
    for sample; do
        if [[ $sample == *@* ]]; then
            schedule_frame_region "$scratch/frame.png" "${sample%@*}" "${sample##*@}" || return 1
            continue
        fi
        IFS=, read -r x y expected <<<"$sample"
        actual=$(pixel "$scratch/frame.png" "$x" "$y") || return 1
        [[ ${actual,,} == "$expected" ]] || return 1
    done
    cp "$scratch/frame.png" "$out/schedule-$label.png"
    printf 'Timetable screenshot %s: %s, %s independent color samples\n' "$label" "$resolution" "$#"
}

search_state() {
    [[ $(grep '^search ' "$MPEI_GPUI_TRACE" | tail -n 1) == "search $1" ]]
}

run_search_scenario() {
    # Give the first-run view a quick, red-capable check against the old app.
    wait_for "first-run search editor and filters" schedule_frame search-01-first-run 800 740 \
        100,139,182338 65,185,365782 70,260,101827
    wait_for "first-run without a selected target" search_state 'schedule open all idle "" []'
    record_first_frame

    # Paste the exact mixed-script query through the real editor. Xdotool's
    # dynamic Unicode keymap can lose the first Cyrillic character on Xvfb.
    printf '%s' 'ТECТ-01' | xclip -selection clipboard -in -target UTF8_STRING
    xdotool key --clearmodifiers ctrl+v
    wait_for "mixed-script local group before fake completion" search_state 'schedule open all searching "ТECТ-01" [ТЕСТ-01]'
    wait_for "debounced query dispatched" trace_line 'dispatch all "ТECТ-01"'
    # Select a different filter while the first fake result is in flight.
    schedule_click 335 197
    wait_for "room filter finishes first" trace_line 'completion auditorium true "ТECТ-01"'
    wait_for "superseded search is rejected" trace_line 'completion all false "ТECТ-01"'
    wait_for "filtered empty state not overwritten" search_state 'schedule open auditorium empty "ТECТ-01" []'
    wait_for "empty result screen and selected room filter" schedule_frame search-02-empty 800 740 \
        336,190,365782 90,280,101827

    xdotool key --clearmodifiers ctrl+a
    xdotool type --clearmodifiers 'T-206'
    wait_for "local room and settled result" search_state 'schedule open auditorium ready "T-206" [Т-206]'
    wait_for "visible selected room result" schedule_frame search-03-room 800 740 \
        90,265,245d67 336,190,365782
    schedule_click 104 270
    wait_for "mouse opens the auditorium target" trace_line 'target auditorium Т-206'
    xdotool key --clearmodifiers Down Return
    wait_for "room has its own lesson, not the group fixture" schedule_state 'schedule 2026-10-05 2:13:45 Стендовые измерения'
    wait_for "room timetable selection screenshot" schedule_frame search-04-room-week 800 740 \
        280,309,245d67 96,218,101827

    xdotool key --clearmodifiers ctrl+f ctrl+2 ctrl+Tab ctrl+1
    wait_for "search input and filter preserved across service tabs" search_state 'schedule open auditorium ready "T-206" [Т-206]'
    timeout 5s xdotool windowmove "$wid" 12 12
    xdotool windowsize --sync "$wid" 1150 740
    wait_for "search retained at wide size" schedule_render '1150 740 wide'
    wait_for "wide search frame" schedule_frame search-05-wide 1150 740 \
        270,139,182338 260,265,245d67
    xdotool windowsize --sync "$wid" 800 740
    wait_for "compact search restored" schedule_render '800 740 compact'
    wait_for "compact search frame" schedule_frame search-06-compact 800 740 \
        90,265,245d67 336,190,365782
    xdotool key --clearmodifiers Escape
    wait_for "returning without changing target keeps lesson open" schedule_state 'schedule 2026-10-05 2:13:45 Стендовые измерения'

    xdotool key --clearmodifiers ctrl+f
    schedule_click 215 197
    xdotool key --clearmodifiers ctrl+a
    xdotool type --clearmodifiers '2'
    wait_for "fake search error preserves local lecturer" search_state 'schedule open lecturer error "2" [Учебный преподаватель 2]'
    wait_for "error and local result visible together" schedule_frame search-07-error 800 740 \
        208,190,365782 90,265,245d67
    xdotool key --clearmodifiers ctrl+a
    xdotool type --clearmodifiers 'zzzzzzz'
    wait_for "explicit search error with no local result" search_state 'schedule open lecturer error "zzzzzzz" []'
    wait_for "full error with no result visible" schedule_frame search-08-error-empty 800 740 \
        208,190,365782 90,265,101827

    schedule_click 118 197
    xdotool key --clearmodifiers ctrl+a
    xdotool type --clearmodifiers 'TECT'
    wait_for "remote discovery extends the ranked local list" search_state 'schedule open group ready "TECT" [ТЕСТ-01|ТЕСТ-02]'
    xdotool key --clearmodifiers Down
    wait_for "Down highlights the second target" schedule_frame search-09-keyboard-result 800 740 \
        100,266,182338 100,322,245d67
    xdotool key --clearmodifiers Return
    wait_for "Enter opens the second group" trace_line 'target group ТЕСТ-02'
    xdotool key --clearmodifiers Down Return
    wait_for "second group has a different timetable" schedule_state 'schedule 2026-10-05 2:15:35 Термодинамика'
    xdotool key --clearmodifiers ctrl+f Up Return
    wait_for "returning to search retains highlighted target and Up selects the first" trace_line 'target group ТЕСТ-01'
}

clipboard_matches() {
    timeout 2s xclip -selection clipboard -out -target UTF8_STRING >"$scratch/clipboard.txt" &&
        cmp -s "$1" "$scratch/clipboard.txt"
}

latest_schedule_target() {
    [[ $(grep '^target ' "$MPEI_GPUI_TRACE" | tail -n 1) == "target $1" ]]
}

run_schedule_scenario() {
    local current=2026-10-05 next=2026-10-12 previous=2026-09-28
    wait_for "compact layout" schedule_render '800 740 compact'
    run_search_scenario
    wait_for "fixed Moscow week" schedule_state "schedule $current none closed"
    printf %s 'synthetic-clipboard-sentinel' >"$scratch/expected-clipboard.txt"
    xclip -selection clipboard -in <"$scratch/expected-clipboard.txt"
    xdotool key --clearmodifiers ctrl+c
    sleep 0.12
    wait_for "empty timetable selection leaves native clipboard unchanged" clipboard_matches "$scratch/expected-clipboard.txt"
    xdotool key --clearmodifiers ctrl+shift+c
    wait_for "copy open lesson leaves the clipboard unchanged without details" clipboard_matches "$scratch/expected-clipboard.txt"
    # Pixel coordinates are in the client. Check the visible late, off-slot
    # and Sunday cells, empty center grid, and the current-day column header.
    wait_for "weekly grid and current day pixels" schedule_frame 01-initial 800 740 \
        96,171,264664 96,218,243b55 777,266,243b55 420,315,101827 186,555,243b55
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
    schedule_click 95 682
    schedule_click 475 682
    wait_for "unmatched room and missing lecturer leave the lesson open" schedule_state "schedule $current 1:09:05 Вне сетки"
    {
        printf '%s\r\n' 'Вне сетки' '' '2026-10-05' 'Время: 09:05–10:10 (МСК)' 'Тип: пр' 'Аудитория: Т-102'
        printf %s 'Группы: ТЕСТ-01'
    } >"$scratch/expected-clipboard.txt"
    xdotool key --clearmodifiers ctrl+c
    wait_for "single lesson exact native clipboard text" clipboard_matches "$scratch/expected-clipboard.txt"

    xdotool key --clearmodifiers Down
    wait_for "Down selects the late lesson period" schedule_state "schedule $current 1:20:30 closed"
    xdotool key --clearmodifiers Return
    wait_for "keyboard selects the late multi-lesson slot" schedule_state "schedule $current 1:20:30 list:2 active:1"
    wait_for "multi-lesson slot and list pixels" schedule_frame 05-slot-list 800 740 \
        186,555,245d67 24,603,182338 600,655,245d67 600,690,293950
    schedule_click 132 697
    wait_for "second lesson is independently accessible" schedule_state "schedule $current 1:20:30 Эксперимент"
    {
        printf '%s\r\n' 'Алгебра' '' '2026-10-05' 'Время: 20:30–21:55 (МСК)' 'Тип: лек' \
            'Преподаватель: Учебный преподаватель 1' 'Аудитория: Т-101' 'Группы: ТЕСТ-01' '' '──────────' '' \
            'Эксперимент' '' '2026-10-05' 'Время: 20:30–21:55 (МСК)' 'Тип: лб' \
            'Преподаватель: Учебный преподаватель 2' 'Аудитория: Т-206'
        printf %s 'Группы: ТЕСТ-01, Подгруппа 2'
    } >"$scratch/expected-clipboard.txt"
    xdotool key --clearmodifiers ctrl+c
    wait_for "both lessons reach the native clipboard even with second detail open" clipboard_matches "$scratch/expected-clipboard.txt"
    cp -- "$scratch/clipboard.txt" "$out/schedule-copy-grouped.txt"
    {
        printf '%s\r\n' 'Эксперимент' '' '2026-10-05' 'Время: 20:30–21:55 (МСК)' 'Тип: лб' \
            'Преподаватель: Учебный преподаватель 2' 'Аудитория: Т-206'
        printf %s 'Группы: ТЕСТ-01, Подгруппа 2'
    } >"$scratch/expected-clipboard.txt"
    xdotool key --clearmodifiers ctrl+shift+c
    wait_for "copy open lesson excludes its slot neighbor" clipboard_matches "$scratch/expected-clipboard.txt"
    cp -- "$scratch/clipboard.txt" "$out/schedule-copy-open-lesson.txt"
    wait_for "the copy action is visible in compact lesson details" schedule_frame copy-open-compact 800 740 \
        765,708,293950 186,555,245d67
    printf %s 'replace-me' | xclip -selection clipboard -in -target UTF8_STRING
    schedule_click 724 708
    wait_for "the copy button copies the same single lesson" clipboard_matches "$scratch/expected-clipboard.txt"
    wait_for "copy preserves the open lesson" schedule_state "schedule $current 1:20:30 Эксперимент"
    xdotool key --clearmodifiers ctrl+f ctrl+a
    xdotool type --clearmodifiers 'T-206'
    printf %s 'T-206' >"$scratch/expected-clipboard.txt"
    xdotool key --clearmodifiers ctrl+a ctrl+c
    wait_for "search input keeps its native copy behavior" clipboard_matches "$scratch/expected-clipboard.txt"
    xdotool key --clearmodifiers Escape
    wait_for "returning from search still shows the same lesson" schedule_state "schedule $current 1:20:30 Эксперимент"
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
    wait_for "the copy action stays visible in the wide sidebar" schedule_frame copy-open-wide 1120 740 \
        867,316,293950 186,555,245d67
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
    xdotool key --clearmodifiers ctrl+g
    wait_for "calendar opens on displayed week" trace_line 'calendar 2026-10-05'
    wait_for "calendar is visible in the compact client" schedule_frame date-compact 800 740 20,110,182338 34,240,245d67
    xdotool windowsize --sync "$wid" 1120 740
    wait_for "calendar layout updated to wide" schedule_render '1120 740 wide'
    wait_for "calendar remains visible and the wider surface was repainted" schedule_frame date-wide 1120 740 20,110,182338 34,240,245d67 1100,710,101827
    xdotool windowsize --sync "$wid" 800 740
    wait_for "restored compact viewport" schedule_render '800 740 compact'
    xdotool key --clearmodifiers Page_Up
    wait_for "calendar browses September without changing the timetable" trace_line 'calendar 2026-09-05'
    wait_for "browsing preserved open lesson" schedule_state "schedule $current 1:20:30 Эксперимент"
    xdotool key --clearmodifiers Escape
    wait_for "calendar cancellation restores the open lesson" schedule_state "schedule $current 1:20:30 Эксперимент"
    wait_for "cancelled calendar restores the lesson visually" schedule_frame date-cancelled 800 740 186,555,245d67 24,603,182338
    schedule_click 126 94
    wait_for "mouse opens the date control" trace_line 'calendar 2026-10-05'
    xdotool key --clearmodifiers Page_Up End
    wait_for "End highlights September 30" trace_line 'calendar 2026-09-30'
    xdotool key --clearmodifiers Return
    wait_for "confirmed date opens its Monday" schedule_state "schedule $previous none closed"
    wait_for "September week is visible" schedule_frame date-september 800 740 96,218,243b55 96,266,101827
    xdotool key --clearmodifiers ctrl+g Page_Down Page_Down Return
    wait_for "confirmed date outside coverage opens the empty week" schedule_state 'schedule 2026-11-23 none closed'
    wait_for "outside fixture coverage shows an empty timetable" schedule_frame date-empty 800 740 96,218,101827
    xdotool key --clearmodifiers Home
    wait_for "Today returns without a stale selection" schedule_state "schedule $current none closed"
    schedule_click 126 94
    schedule_click 142 362
    wait_for "mouse selects October 28" trace_line 'calendar 2026-10-28'
    schedule_click 150 441
    wait_for "mouse confirms the chosen date" schedule_state 'schedule 2026-10-26 none closed'
    xdotool key --clearmodifiers Home
    wait_for "Today works after mouse confirmation" schedule_state "schedule $current none closed"

    xdotool key --clearmodifiers Down Down Return Down Return
    wait_for "related links are in the second grouped lesson" schedule_state "schedule $current 1:20:30 Эксперимент"
    wait_for "second grouped lesson is painted before activating a related link" schedule_frame related-compact 800 740 \
        186,555,245d67 24,603,182338 145x19+24+674@9acaec 320x19+400+674@9acaec
    schedule_click 95 682
    wait_for "clicking the room opens its typed schedule" grep -Fxq 'target auditorium Т-206'         "$MPEI_GPUI_TRACE"
    wait_for "room opens on the origin week" schedule_state "schedule $current none closed"
    xdotool key --clearmodifiers Down Return
    wait_for "destination room shows its synthetic lesson" schedule_state "schedule $current 2:13:45 Стендовые измерения"

    xdotool key --clearmodifiers ctrl+f ctrl+a
    xdotool type --clearmodifiers 'TECT'
    wait_for "group search can reopen the source timetable" search_state 'schedule open group ready "TECT" [ТЕСТ-01|ТЕСТ-02]'
    schedule_click 104 270
    wait_for "group is restored before changing weeks" latest_schedule_target 'group ТЕСТ-01'
    xdotool key --clearmodifiers Page_Down Down Return
    wait_for "non-current week contains a related lecturer" schedule_state "schedule $next 1:11:10 Моделирование"
    timeout 5s xdotool windowsize --sync "$wid" 1120 740
    wait_for "wide related link layout" schedule_render '1120 740 wide'
    wait_for "wide lesson detail and repaint" schedule_frame related-wide 1120 740 \
        852,134,182338 1100,710,101827 165x24+859+202@9acaec 225x43+859+233@9acaec
    xdotool key --clearmodifiers Tab
    wait_for "Tab visibly focuses the room" schedule_frame related-room-focus 1120 740 16x22+1075+203@365782
    xdotool key --clearmodifiers Tab
    wait_for "second Tab visibly focuses the lecturer" schedule_frame related-lecturer-focus 1120 740 16x43+1075+233@365782
    xdotool key --clearmodifiers Return
    wait_for "Tab and Enter open the lecturer, not the room" latest_schedule_target 'lecturer Учебный преподаватель 2'
    wait_for "lecturer retains the non-current week" schedule_state "schedule $next none closed"
    xdotool key --clearmodifiers Down Return
    wait_for "lecturer destination shows its next-week lesson" schedule_state "schedule $next 2:11:10 Продолжение: Семинар по полям"

    xdotool key --clearmodifiers ctrl+f ctrl+a
    xdotool type --clearmodifiers 'TECT'
    wait_for "find the original fixture group for the short-window list" search_state 'schedule open group ready "TECT" [ТЕСТ-01|ТЕСТ-02]'
    xdotool key --clearmodifiers Return
    wait_for "fixture group opens before resizing" latest_schedule_target 'group ТЕСТ-01'
    xdotool key --clearmodifiers Home
    xdotool windowsize --sync "$wid" 680 500
    wait_for "compact minimum viewport for grouped slot" schedule_render '680 500 compact'
    xdotool key --clearmodifiers Down Down
    wait_for "offscreen late slot is selected before opening the list" schedule_state "schedule $current 1:20:30 closed"
    wait_for "original scrolled position before opening the list" schedule_frame short-group-before 680 500 \
        96,456,245d67 164,493,245d67
    xdotool key --clearmodifiers Return
    wait_for "grouped list opens with first lesson selected" schedule_state "schedule $current 1:20:30 list:2 active:1"
    wait_for "first grouped lesson is visibly highlighted" schedule_frame short-group-list 680 500 \
        350x72+215+420@245d67
    xdotool key --clearmodifiers Down Return
    wait_for "opening the highlighted second lesson" schedule_state "schedule $current 1:20:30 Эксперимент"
    xdotool key --clearmodifiers Escape
    wait_for "returning from details keeps the second grouped lesson selected" schedule_state "schedule $current 1:20:30 list:2 active:2"
    wait_for "return restores the second group selection visibly" schedule_frame short-group-return 680 500 \
        350x72+215+420@245d67
    xdotool key --clearmodifiers Escape
    wait_for "returning to the timetable keeps the grouped slot" schedule_state "schedule $current 1:20:30 closed"
    wait_for "closing the list restores the prior scrolled viewport" schedule_frame short-group-closed 680 500 \
        96,456,245d67 164,493,245d67

    xdotool key --clearmodifiers ctrl+q
    closed() { ! kill -0 "$pid" 2>/dev/null; }
    wait_for "normal window shutdown" closed
    wait "$pid"
    pid=
    printf 'Linux GPUI Schedule passed (real X11 search, fixture weeks, details, tab state, resize and screenshots).\n'
}
