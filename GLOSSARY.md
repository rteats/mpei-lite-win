# MPEI Lite Win

An unofficial desktop companion for students of Moscow Power Engineering Institute, covering university timetables, academic records and mail.

## Language

### Schedule

**Schedule target**:
A group, lecturer or room whose timetable the user can view.
_Avoid_: Account, calendar

**Schedule week**:
The timetable for one schedule target and one Monday-starting week in Moscow time.

**Lesson**:
A scheduled teaching activity with an official subject name, type, start and end times, room, lecturer and participating groups.

**Lesson period**:
One of the university's standard numbered teaching time slots, determined by the actual lesson start time rather than the lesson's position in a list.
_Avoid_: Row number

**Favorite schedule**:
A schedule target saved by the user for quick access, optionally with a custom display name.

**Subject alias**:
A user-defined alternative display name for a subject, distinct from its official name.

### BARS

**BARS student**:
The student whose own academic records are accessible through the authenticated university account; an account may also have group-management permissions.

**Discipline**:
An academic subject within a student's semester, with assessment activities and scores.

**Assessment activity**:
A graded or planned academic task within a discipline, possibly with an assigned weight and academic week.

**Grade change**:
A newly recorded or corrected grade relative to an earlier snapshot of the same student's semester.

**Academic snapshot**:
A dated record of the student's academic data as last successfully retrieved from BARS.

### Mail

**University mailbox**:
The user's active university email account, independent of the BARS account.

**Mail folder**:
A server mailbox collection such as Inbox, Sent, Drafts or a custom folder.

**Mail draft**:
An unfinished outgoing message with recipients, subject, body and optional attachments, belonging to one mailbox.

**Uncertain delivery**:
A send attempt whose server outcome cannot yet be confirmed, distinct from a confirmed failed send.

**Notification checkpoint**:
An account-specific record of previously observed messages used to identify genuinely new incoming mail.
