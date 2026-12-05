# Schedule behavior contract

Reference: Android revision [70d3683](https://github.com/rteats/mpei-lite/tree/70d3683f5f12125f6272311ecbbef29a86c3e62c). See ScheduleRepository, ScheduleSearchRanking, ScheduleCacheRetention, TimetableData, LessonPeriods and MainViewModel.

- Weekly timetable, days as columns, periods as rows; include Sunday when populated. Standard periods start at 09:20, 11:10, 13:45, 15:35, 17:20, 18:55 and 20:30 Moscow time. Use one cell per day and actual start time; do not silently discard nonstandard times. Show the first lesson with a +N count, and open a list when the slot has multiple lessons. Single lessons open details directly.
- Start with subject, lesson type, room and time in each cell. Tune density by human testing.
- Details show full subject, lecturer, room, time and groups; selectable text and links to lecturer/room schedules. From grouped details, return to the same selection in the list. Ctrl+C on the grid copies the whole selected slot, with full details separated by lesson. No campus map.
- Arrow keys move among populated slots and wrap within the week. Prefer the current row or column; otherwise move to the next populated day or period in that direction, selecting the closest cell on the other axis (earlier coordinate breaks ties). Bring the selected cell into view.
- Port existing search normalization, fuzzy ranking, Cyrillic/Latin code equivalents, type filters, favorites, recent history and cached results. Local search immediate, remote debounced, old responses ignored.
- Restore last selected schedule on launch; first run shows unauthenticated schedule search. Support custom favorite names and subject aliases.
- Previous/next week, Today and direct date selection; do not fetch while merely browsing the date picker.
- Display cache immediately, asynchronously refresh current week on startup, use historical cache, force network on manual refresh, retain cache on errors and show retry when no cache exists. Distinguish cached and synchronized data. Preserve 12 weeks behind and 26 ahead of current Monday as cache retention bounds.
- Official times, current day, academic week and lesson progress use Moscow time.
- Port alias and abbreviation rules, use full names where space permits, subtle lesson-type colors with text equivalents and high-contrast compatibility.
- No aggressive prefetching; consider adjacent-week idle prefetch only if measured/user-tested benefit warrants it.

## Acceptance examples

- A lesson at 20:30 is period 7 even if it is the day's only lesson.
- Two lessons starting at the same time remain independently accessible.
- A search for a mixed Cyrillic/Latin group code ranks as in the Android reference.
- Switching target or week during a request cannot replace the new selection with the old result.
- Cached current week is usable before a server response; failed refresh does not erase it.
- A computer set to another time zone still displays university times unchanged.

The actual control implementation and dimensions remain subject to testing.
