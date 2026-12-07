# Drives the real cached timetable through the shared X11 harness.
run_cache_scenario() {
    wait_for "restored current week shows cache immediately" trace_line 'refresh cache pending'
    wait_for "cached refresh status is painted" schedule_frame cache-01-pending 800 740 470,126,182338
    xdotool key --clearmodifiers Down Return
    wait_for "cached lesson can open while checking" schedule_state 'schedule 2026-10-05 1:09:05 Кешированное занятие'
    wait_for "failure keeps visible cache" trace_line 'refresh cache error'
    wait_for "failure does not change the cached lesson" schedule_state 'schedule 2026-10-05 1:09:05 Кешированное занятие'
    wait_for "cached error and retry draw" schedule_frame cache-02-error 800 740 470,126,422934 24,735,101827
    schedule_click 621 126
    wait_for "retry synchronizes current week" trace_line 'refresh network ready'
    wait_for "synchronized status paints" schedule_frame cache-03-synced 800 740 470,126,17413d
    xdotool key --clearmodifiers Down Return
    wait_for "fresh lesson is actually displayed" schedule_state 'schedule 2026-10-05 1:09:05 Свежее занятие'
    xdotool key --clearmodifiers F5 Page_Down
    wait_for "next week opened while refresh was pending" schedule_state 'schedule 2026-10-12 none closed'
    wait_for "response from previous week was rejected" trace_line 'refresh stale result ignored'
    wait_for "same next-week timetable after the response" schedule_state 'schedule 2026-10-12 none closed'
    xdotool key --clearmodifiers Home F5 ctrl+f
    xdotool type --clearmodifiers 'T-206'
    wait_for "fixture room found while group refresh is pending" search_state 'schedule open all ready "T-206" [Т-206]'
    xdotool key --clearmodifiers Return
    wait_for "another target opens" trace_line 'target auditorium Т-206'
    stale_twice() { [[ $(grep -c '^refresh stale result ignored$' "$MPEI_GPUI_TRACE") == 2 ]]; }
    wait_for "in-flight group reply stays stale after changing target" stale_twice
    xdotool key --clearmodifiers Down Return
    wait_for "room kept its own timetable" schedule_state 'schedule 2026-10-05 2:13:45 Стендовые измерения'
    xdotool key --clearmodifiers ctrl+q
    closed() { ! kill -0 "$pid" 2>/dev/null; }
    wait_for "normal window shutdown" closed
    wait "$pid"
    pid=
    grep -Fq 'Свежее занятие' "$profile_dir/weeks/group-1-2026-10-05.json"
    echo 'Linux GPUI cache refresh, retry and stale-response checks passed.'
}
