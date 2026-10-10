# Design 126 — Public clocks, calendars and time text

## Authority and scope

Implemented as part of [Design 118](118-stdlib-after-rc3.md)'s fourth group, on macOS. This
implements all 24 operations of [Design 100](100-clocks-calendars-and-timers.md). Core's exact
time values, CalendarContext and explicit Clock grant, Designs 52, 63 and 75 and the 0.0.2
closed-type semantics govern it.

Rava.Time depends on Rava.String and Rava.IO. Twenty-three kernels occupy
358–380; time data version is ordinary Rava returning jiff-tzdb-0.1.8. Existing
Core operations keep their contracts. The pinned database is IANA 2026c, verified
from the cached dependency; no dependency download or database update is needed.

## Values and ordering

Stopwatch, Schedule and CivilDate use public closed records with private fields.
Stopwatch holds a host domain and monotonic reading; Schedule also holds its
positive interval, next deadline and MissedTicks policy. They are immutable,
copyable values without equality or order. Every clock operation checks the
explicit Clock grant and the value's host domain. Task copies share that domain;
independent hosts reject foreign values. No background timer or affine owner is
created, so there is nothing to close.

CivilDate stores a signed day ordinal relative to 1970-01-01. It supports order
through an ordinary private Rava key function, using the released 0.2
`supports order using function` facility. Equality follows that same key.
This resolves Design 100 decisions 8 and the Shape section, and supersedes its
canonical-text storage proposal. Design 75's old closed-type restriction is
superseded for this type by the already released explicit comparison facility.
No general ordering permission is added to opaque runtime carriers.

Dates use the proleptic Gregorian calendar, including year zero, in the inclusive
range -9999..9999. Constructors validate every component; invalid components give
InvalidCivilTime and an out-of-range year gives OutOfRange. Rendered years have
four digits, with a leading minus for negative years. CivilDate parsing accepts
exactly this form; -0000 is accepted and canonicalizes to 0000. Month addition
precedes day addition; Reject reports MonthEnd if constraining the intermediate
date would change its day. Signed day differences and ordering use ordinals.

## Clock and waiting behavior

The first six operations preserve Design 100's signatures and TimerIssue cases.
Checks occur in this order: grant and host identity, clock availability,
argument/timer range, cancellation. Host monotonic arithmetic uses checked u64
nanoseconds and the existing maximum finite wait i64::MAX. Elapsed time refuses
a reading earlier than its stopwatch with Unavailable. Zero duration and already
passed deadlines return promptly after authority and cancellation checks.

Waiting suspends the task's scheduler lease, then polls cancellation and grant
revocation at bounded intervals of at most 5 ms. It reacquires execution capacity
before publishing the result. Suspended waiting consumes no execution steps.
An active process-guard ticket covers the wait and is settled on every normal
return; the guard's existing cleanup grace handles a stalled host.
The explicit memory/test host advances its selected monotonic reading to the
requested target instead of sleeping. An absent selected clock stays Unavailable.
Real host waits use the process monotonic origin and never the wall clock.

A schedule's first deadline is creation time plus its interval. Burst waits for
that stored deadline (or returns immediately if it passed), advances it by one
interval and reports zero skipped ticks. Skip uses the stored deadline if it is
at or after the current reading. If it is earlier, it selects the first strictly
future tick and reports the number skipped. The next schedule is one interval
past the delivered tick. Overflow of either returned deadline is InvalidLimit;
the check precedes waiting. Exact equality with a deadline delivers that tick.

## Calendar conversion and text

calendar context validates the explicit zone and installs the pinned version,
Gregorian calendar and the supplied gap, overlap and month-end policies.
Conversions reject a foreign version before zone lookup, then use the pinned
zone data and Core's existing gap/fold resolver. They never inspect host locale,
clock or time zone. Civil parts and date parts expose exact numerical components.
weekday uses Monday through Sunday in that order.

Core Instant and Duration have arbitrary-precision nanoseconds. RFC 3339 has a
bounded year range. Therefore render instant returns
`Outcome<String,TimeTextIssue>` and gives OutOfRange for a timestamp outside
0000..9999; this explicitly supersedes the String-only result in Design 100's
Shape table. Successful rendering uses UTC, uppercase T/Z and the shortest exact
fraction. parse instant accepts four-digit years, uppercase T or lowercase t,
Z/z or a signed HH:MM offset, and 1–9 fractional digits. Calendar/offset range
errors give OutOfRange; a syntactically placed second 60 gives LeapSecond.
Malformed text gives Unexpected at the first mismatching Unicode scalar;
end-of-input uses the scalar count. Valid text plus trailing input is Unexpected
at the first trailing scalar. Fractional precision beyond nine digits is
Unexpected at the tenth digit. POSIX semantics retain no leap-second value.

Duration rendering uses weeks, days, hours, minutes, seconds, milliseconds,
microseconds and nanoseconds, largest first, singular for one, and 0 seconds for
zero. Parsing accepts nonnegative decimal integer terms separated by single
ASCII spaces, each number followed by one space and its singular or plural unit;
terms may repeat or appear in any order. Empty input, signs, fractions, unknown
units, doubled spaces and trailing spaces give Unexpected at the first mismatch.
The arbitrary-precision sum follows the configured integer limit. Arithmetic
limits remain execution faults; they are never converted to typed parse failures.

## Cost, reach and qualification

Text visits, integer bit work, temporary buffers and managed publication are
charged to the existing execution budgets and poll cancellation. Zone decoding
admits 32 times the pinned zone-data length plus 64 KiB of temporary storage,
and linear parsing work, before invoking the cached backend. Backend calls have
cancellation checks on both sides. This replaces Design 100 decision 11's
constant-cost assumption for arbitrary-precision arithmetic and its omission of
execution guards. Output strings are sized and admitted before allocation.

Changes reach the bundled catalog, bridge identity, source/compiler verification,
runtime, host timers, documentation and extracted-library qualification. Focused
checks cover every operation on both engines, negative/zero/leap dates, BCE order,
month boundaries, DST gaps/folds, equivalent offsets, pre-epoch fractions,
malformed scalar positions, duration roundtrips, budget refusal, clock domains,
revocation, cancellation and both schedule policies. Scheduler tests exercise a
waiting task releasing capacity.

## Review reconciliation

RFC 3339 rendering uses civil-date arithmetic directly, covering the full UTC
range through 9999-12-31T23:59:59.999999999Z. The narrower jiff::Timestamp range
applies only to zone conversion, where unsupported endpoints return OutOfRange.
Parsing accepts a valid local four-digit date and offset even when normalization
lands in year -1 or 10000, because its result is the unbounded Core Instant.
Such a result returns OutOfRange when rendered in this RFC 3339 profile.

Time parsing validates the entire grammar first, then detects second 60, then
checks date and offset ranges. Thus 2026-13-01T00:00:60Z is LeapSecond;
2026-01-01T00:00:60Zx is Unexpected at 20; and malformed trailing input outranks
an invalid offset. Non-ASCII input uses its Unicode scalar position. The tenth
fractional digit is the first syntax error even if later fields are invalid.

The memory host's selected clock becomes shared storage across task forks.
Automatic waits advance it with max(current,target); past deadlines and Burst
never move it backward. Explicit test setup may set a reading to exercise
backward-clock refusal. Parent and sibling reads observe every advancement.

The host wait settles its ticket before runtime scheduler reacquisition begins.
The ticket observes cancellation and the timer deadline plus cleanup grace only
while the host timer is pending. Queueing to resume execution is scheduler work.
After reacquisition, authority, availability and cancellation are checked again
before result publication. The timer and resumed callback have distinct budgets.

Qualification measures allocation across unique pinned zone payloads and checks
the declared temporary envelope before decoding, including exact/one-below limits.
