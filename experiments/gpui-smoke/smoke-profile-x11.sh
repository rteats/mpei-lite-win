# Synthetic profile accepts an explicit harness directory and nothing else.
profile_state() {
    [[ $(grep '^profile ' "$MPEI_GPUI_TRACE" | tail -n 1) == "profile $1" ]]
}

relaunch_profile() {
    if [[ -n $pid ]]; then
        xdotool key --clearmodifiers ctrl+q
        wait_for "old profile window closed" profile_exited
        wait "$pid"
        pid=
    fi
    local name=$1
    export MPEI_GPUI_TRACE="$out/$name-events.log"
    started_ms=$(date +%s%3N)
    launch_app "$out/$name-app.log"
    wait_for "profile window visible" window
    timeout 5s xdotool windowfocus --sync "$wid"
    wait_for "profile window rendered" schedule_render '800 740 compact'
}

profile_exited() {
    ! kill -0 "$pid" 2>/dev/null
}

run_profile_scenario() {
    wait_for "missing profile starts in search" search_state 'schedule open all idle "" []'
    wait_for "first-run GUI" schedule_frame profile-01-missing 800 740 100,139,182338 65,185,365782
    record_first_frame
    xdotool type --clearmodifiers '01'
    wait_for "main group selected" search_state 'schedule open all ready "01" [ТЕСТ-01]'
    wait_for "group result visible before pinning" schedule_frame profile-01b-result 800 740 85,268,245d67
    schedule_click 680 280
    wait_for "mouse pins the current search result" profile_state 'favorites=[ТЕСТ-01] recent=[] selected=-'
    xdotool key --clearmodifiers F2
    xdotool type --clearmodifiers 'Synthetic favorite'
    xdotool key --clearmodifiers Return
    wait_for "custom favorite name saved" profile_state 'favorites=[Synthetic favorite] recent=[] selected=-'
    xdotool key --clearmodifiers ctrl+a
    xdotool type --clearmodifiers 'Synthetic favorite'
    wait_for "custom name finds its original group target" search_state 'schedule open all ready "Synthetic favorite" [ТЕСТ-01]'
    wait_for "alias-only result is visible" schedule_frame profile-01c-alias-result 800 740 80,268,245d67
    xdotool key --clearmodifiers F2 ctrl+a
    xdotool type --clearmodifiers 'Renamed favorite'
    xdotool key --clearmodifiers Return
    wait_for "renamed favorite is saved" profile_state 'favorites=[Renamed favorite] recent=[] selected=-'
    wait_for "old alias has no selectable row" schedule_frame profile-01d-no-stale-result 800 740 80,268,101827
    wait_for "renaming removes the stale result without editing the query" search_state 'schedule open all empty "Synthetic favorite" []'
    xdotool key --clearmodifiers ctrl+a
    xdotool type --clearmodifiers 'Renamed favorite'
    wait_for "new alias opens the same canonical target" search_state 'schedule open all ready "Renamed favorite" [ТЕСТ-01]'
    xdotool key --clearmodifiers Return
    wait_for "opening group records the recent target" profile_state 'favorites=[Renamed favorite] recent=[ТЕСТ-01] selected=ТЕСТ-01'
    xdotool key --clearmodifiers ctrl+f ctrl+a
    xdotool type --clearmodifiers 'T-206'
    wait_for "room found" search_state 'schedule open all ready "T-206" [Т-206]'
    xdotool key --clearmodifiers Return
    wait_for "recent order newest first" profile_state 'favorites=[Renamed favorite] recent=[Т-206|ТЕСТ-01] selected=Т-206'
    xdotool key --clearmodifiers ctrl+f ctrl+a BackSpace Return
    wait_for "keyboard opens saved room without duplicating recent" profile_state 'favorites=[Renamed favorite] recent=[Т-206|ТЕСТ-01] selected=Т-206'
    wait_for "room schedule displayed" search_state 'schedule closed all idle "" []'

    relaunch_profile restored
    wait_for "profile restored before first input" profile_state 'favorites=[Renamed favorite] recent=[Т-206|ТЕСТ-01] selected=Т-206'
    wait_for "restored room directly opens timetable" search_state 'schedule closed all idle "" []'
    xdotool key --clearmodifiers Down Return
    wait_for "restored typed key opens the room lesson" schedule_state 'schedule 2026-10-05 2:13:45 Стендовые измерения'
    wait_for "restored room screenshot" schedule_frame profile-02-restored 800 740 280,309,245d67 96,218,101827
    xdotool key --clearmodifiers ctrl+f
    wait_for "visible favorites, recents and their highlight" schedule_frame profile-03-saved 800 740 80,308,245d67 80,404,182338 80,460,182338
    timeout 5s xdotool windowmove "$wid" 12 12
    xdotool windowsize --sync "$wid" 1150 740
    xdotool mousemove --window "$wid" 2 2
    wait_for "saved targets at wide layout" schedule_render '1150 740 wide'
    wait_for "wide saved screenshot" schedule_frame profile-04-wide 1150 740 100,308,101827 250,308,245d67 250,404,182338 250,460,182338 1100,600,101827
    xdotool windowsize --sync "$wid" 800 740
    xdotool mousemove --window "$wid" 2 2
    wait_for "saved targets compact again" schedule_render '800 740 compact'
    wait_for "saved targets compact repaint" schedule_frame profile-04b-compact 800 740 80,308,245d67 80,404,182338
    xdotool key --clearmodifiers F2 ctrl+a BackSpace Return
    wait_for "empty custom name restores original" profile_state 'favorites=[ТЕСТ-01] recent=[Т-206|ТЕСТ-01] selected=Т-206'
    xdotool key --clearmodifiers ctrl+d
    wait_for "removing favorite preserves recent order" profile_state 'favorites=[] recent=[Т-206|ТЕСТ-01] selected=Т-206'
    xdotool key --clearmodifiers Down Return
    wait_for "keyboard opens older recent and moves it to front" profile_state 'favorites=[] recent=[ТЕСТ-01|Т-206] selected=ТЕСТ-01'
    xdotool key --clearmodifiers ctrl+q
    wait_for "profile writes flushed on clean quit" profile_exited
    wait "$pid"
    pid=
    printf '%s\n' 'invalid synthetic profile' >"$profile_dir/profile.json"

    relaunch_profile invalid
    wait_for "invalid profile falls back to fresh search" search_state 'schedule open all idle "" []'
    wait_for "invalid preferences are ignored" profile_state 'favorites=[] recent=[] selected=-'
    wait_for "corrupt recovery screenshot" schedule_frame profile-05-recovery 800 740 100,139,182338 65,185,365782
    xdotool key --clearmodifiers ctrl+q
    wait_for "profile experiment exits" profile_exited
    wait "$pid"
    pid=
    echo 'Linux GPUI synthetic profile passed (favorites, recent order, restart and corrupt recovery).'
}

portable_process() {
    [[ $(readlink "/proc/$pid/exe") == "$portable_dir/MPEI-Lite-GPUI" &&
       $(readlink "/proc/$pid/cwd") == "$portable_dir" ]]
}

run_portable_scenario() {
    portable_process || { echo "GPUI did not start from the standalone folder." >&2; return 1; }
    wait_for "first run starts in search" profile_state 'favorites=[] recent=[] selected=-'
    wait_for "first-run search painted" schedule_frame portable-first 800 740 100,139,182338 65,185,365782
    xdotool type --clearmodifiers '01'
    wait_for "fixture group found" search_state 'schedule open all ready "01" [ТЕСТ-01]'
    xdotool key --clearmodifiers ctrl+d Return
    wait_for "group and favorite recorded" profile_state 'favorites=[ТЕСТ-01] recent=[ТЕСТ-01] selected=ТЕСТ-01'
    xdotool key --clearmodifiers ctrl+u
    wait_for "selected timetable painted" schedule_frame portable-selected 800 740 96,171,264664 96,218,243b55 420,315,101827
    if grep -q '^app-update ' "$MPEI_GPUI_TRACE"; then
        echo "Ordinary standalone launch used the test updater." >&2
        return 1
    fi

    relaunch_profile portable-restored
    portable_process || { echo "GPUI did not reopen from the standalone folder." >&2; return 1; }
    wait_for "standalone profile restored before input" profile_state 'favorites=[ТЕСТ-01] recent=[ТЕСТ-01] selected=ТЕСТ-01'
    wait_for "restored timetable painted" schedule_frame portable-restored 800 740 96,171,264664 96,218,243b55 420,315,101827
    xdotool key --clearmodifiers ctrl+q
    wait_for "standalone client closed normally" profile_exited
    wait "$pid"
    pid=
    (cd "$portable_dir"; sha256sum -c "$out/executable.sha256")
    [[ $(find "$portable_dir" -mindepth 1 -maxdepth 1 -printf '%f\n') == MPEI-Lite-GPUI ]]
    echo "Standalone GPUI reopened the saved synthetic timetable."
}
