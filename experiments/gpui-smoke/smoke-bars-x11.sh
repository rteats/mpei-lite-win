# Sourced by smoke-linux.sh after setting up the authenticated virtual display.
type_bars_fixture() {
    xdotool type --clearmodifiers 'fixture'
    xdotool key --clearmodifiers Tab
    xdotool type --clearmodifiers 'demo-pass'
    xdotool key --clearmodifiers Tab
}

bars_status_frame() {
    local label=$1 ink
    timeout 5s import -silent -window "$wid" "$scratch/frame.png" 2>/dev/null || return 1
    # The pending message ends left of this crop. Count light glyph pixels
    # rather than exact foreground colors, which vary with hinting and fonts.
    ink=$(convert "$scratch/frame.png" -crop 250x20+240+158 +repage -colorspace Gray \
        -threshold 45% -format '%[fx:mean*w*h]' info:) || return 1
    awk -v ink="$ink" 'BEGIN { exit !(ink >= 30) }' || return 1
    cp "$scratch/frame.png" "$out/schedule-bars-$label.png"
}

run_bars_scenario() {
    local scenario=$1
    wait_for "synthetic Schedule startup" render_at_least 680 500
    if [[ $scenario == --bars-login ]]; then
        xdotool type --clearmodifiers '01'
        wait_for "the Schedule target before BARS" trace_line 'completion all true "01"'
        xdotool key --clearmodifiers Return Down Return
        wait_for "open Schedule lesson before BARS" schedule_state 'schedule 2026-10-05 1:09:05 Вне сетки'
    fi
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
        trace_count 'bars-fixture delivery-pending' 0
        xdotool key --clearmodifiers Tab Return Return
        wait_for "one explicit delivery request" trace_count 'bars-fixture delivery-pending' 1
        xdotool key --clearmodifiers Escape
        wait_for "cancelled delivery cannot restore the challenge" trace_line 'bars-fixture delivery-ignored'
        trace_count 'bars-fixture delivery-sent' 0
        type_bars_fixture
        xdotool key --clearmodifiers Return
        wait_for "an explicit fresh sign-in restores the code prompt" trace_count 'bars-fixture code' 2
        xdotool key --clearmodifiers Tab Return Return
        wait_for "simulated code delivery succeeds" trace_count 'bars-fixture delivery-sent' 1
        trace_count 'bars-fixture delivery-pending' 2
        wait_for "delivery status is painted" bars_status_frame delivery-sent
        trace_count 'bars-fixture confirm-pending' 0
        xdotool key --clearmodifiers Tab
        xdotool type --clearmodifiers '11111'
        xdotool key --clearmodifiers Tab
        wait_for "masked code input is visible" schedule_frame bars-code-masked 800 740 30,200,293950
        xdotool key --clearmodifiers Return
        trace_count 'bars-fixture confirm-pending' 0
        xdotool key --clearmodifiers Tab Tab
        xdotool type --clearmodifiers '1'
        xdotool key --clearmodifiers Tab Return Return
        wait_for "one complete six-digit submission" trace_count 'bars-fixture confirm-pending' 1
        xdotool key --clearmodifiers Escape
        wait_for "cancelled confirmation stays signed out" trace_line 'bars-fixture confirm-ignored'
        trace_count 'bars-fixture confirmed' 0
        type_bars_fixture
        xdotool key --clearmodifiers Return
        wait_for "new sign-in asks for a code" trace_count 'bars-fixture code' 3
        xdotool key --clearmodifiers Tab Return
        wait_for "fresh delivery succeeds" trace_count 'bars-fixture delivery-sent' 2
        xdotool key --clearmodifiers Tab
        xdotool type --clearmodifiers '111111'
        xdotool key --clearmodifiers Tab Return
        wait_for "wrong code is distinctly rejected" trace_line 'bars-fixture code-rejected'
        wait_for "wrong-code status is painted" bars_status_frame confirm-rejected
        xdotool key --clearmodifiers Tab
        xdotool type --clearmodifiers '222222'
        xdotool key --clearmodifiers Tab Return Return
        wait_for "correct retry completes the same challenge" trace_line 'bars-fixture confirmed'
        wait_for "successful confirmation is painted" bars_status_frame confirmed
        wait_for "verified grades and freshness are painted" schedule_frame bars-verified-grades 800 740 \
            250x25+29+182@e9eff8 280x55+29+210@e9eff8
        trace_count 'bars-fixture delivery-pending' 3
        trace_count 'bars-fixture confirm-pending' 3
        trace_count 'bars-fixture confirmed' 1
        xdotool key --clearmodifiers Escape
        wait_for "cancelling the grades display clears the report" schedule_frame bars-grades-cleared 800 740 430,226,182338
        xdotool key --clearmodifiers ctrl+1
        wait_for "the same Schedule lesson returns from BARS" schedule_state 'schedule 2026-10-05 1:09:05 Вне сетки'
    elif [[ $scenario == --bars-limited ]]; then
        xdotool key --clearmodifiers Return
        wait_for "rate-limited fixture reaches the code prompt" trace_line 'bars-fixture code'
        trace_count 'bars-fixture delivery-pending' 0
        schedule_click 65 201
        wait_for "simulated rate limit remains distinct" trace_line 'bars-fixture delivery-limited'
        trace_count 'bars-fixture delivery-pending' 1
        trace_count 'bars-fixture delivery-sent' 0
        wait_for "delivery status is painted" bars_status_frame delivery-limited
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
    if grep -F -e 'demo-pass' -e '111111' -e '222222' "$out/events.log" "$out/app.log"; then
        printf 'The disposable test value appeared in a log.\n' >&2
        return 1
    fi
    xdotool key --clearmodifiers ctrl+q
    wait "$pid"
    pid=
}
