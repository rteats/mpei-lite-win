# Public room lookup from a lesson (#94)

Local native X11, 800×740, Mesa llvmpipe, release profile, synthetic Schedule wire replay. No university traffic or real records.

- [Before](before.png): the upcoming-week lesson shows `Т-206` as plain text. Adding the synthetic room to the replay and running the new Tab/Enter check against main `58c761c` timed out; the original lesson stayed open.
- [Room search](room-search.png): Tab/Enter opens the existing search with `Т-206` and the room filter. No room timetable request happens before selection. Escape brings the same physics lesson back.
- [Room week](room-week.png): mouse activation of the same lesson room and selection of the result opens `Т-206` for October 12, not the current October 5 week. Ordinary Ctrl+F selection afterwards still opens the current week.

The same assertions run in `smoke-linux.sh --wire`. These captures establish behavior, not a performance or Windows-device claim.
