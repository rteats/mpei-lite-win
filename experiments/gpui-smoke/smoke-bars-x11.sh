# Sourced by smoke-linux.sh after setting up the authenticated virtual display.
type_bars_fixture() {
    xdotool type --clearmodifiers 'fixture'
    xdotool key --clearmodifiers Tab
    xdotool type --clearmodifiers 'demo-pass'
    xdotool key --clearmodifiers Tab
}

run_bars_scenario() {
    local scenario=$1
    wait_for "synthetic Schedule startup" render_at_least 680 500
    xdotool key --clearmodifiers ctrl+2
    wait_for "the fixture BARS form" schedule_frame bars-form 800 740 30,90,182338
    type_bars_fixture
    if [[ $scenario == --bars-login ]]; then
        timeout 5s import -silent -window "$wid" "$out/schedule-bars-masked.png"
        xdotool key --clearmodifiers Return Return
        wait_for "one submitted BARS attempt" trace_count 'bars-fixture pending' 1
        xdotool key --clearmodifiers Escape
        wait_for "cancel returns to sign-in" trace_line 'bars-fixture cancelled'
        wait_for "the late challenge is ignored" trace_line 'bars-fixture ignored'
        trace_count 'bars-fixture code' 0
        wait_for "reopened BARS form" schedule_frame bars-cancelled 800 740 30,90,182338
        type_bars_fixture
        xdotool key --clearmodifiers Return
        wait_for "a new explicit attempt reaches the code screen" trace_line 'bars-fixture code'
        trace_count 'bars-fixture pending' 2
        trace_count 'bars-fixture code' 1
        timeout 5s import -silent -window "$wid" "$out/schedule-bars-code.png"
    else
        local result=denied other=bad-password
        if [[ $scenario == --bars-rejected ]]; then
            result=bad-password
            other=denied
        fi
        if [[ $scenario == --bars-refusal ]]; then
            schedule_click 54 282
        else
            xdotool key --clearmodifiers Return
        fi
        wait_for "the distinct status $result" trace_line "bars-fixture $result"
        trace_count "bars-fixture $other" 0
        trace_count 'bars-fixture pending' 1
        trace_count 'bars-fixture code' 0
        timeout 5s import -silent -window "$wid" "$out/schedule-bars-$result.png"
    fi
    if grep -F 'demo-pass' "$out/events.log" "$out/app.log"; then
        printf 'The disposable test value appeared in a log.\n' >&2
        return 1
    fi
    xdotool key --clearmodifiers ctrl+q
    wait "$pid"
    pid=
}
