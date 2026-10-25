# Design 100 — Clocks, calendars and timers

**Status:** Implemented as `Rava.Time` by [Design 126](126-clocks-calendars-implementation.md),
which records the decisions taken while implementing it. It answers "public sleep, scheduling and
formatting operations, monotonic and civil clock-domain distinctions and a pinned dataset update
policy" (capability VAL-05). Governing records: SPECIFICATION R009, R011, R050, R051, R053, R054;
LIBRARY §5 (the time types, the Clock grant and the pinned `jiff-tzdb` data); Design 63 (`Wait`, `Deadline` and cancellation); Design 52
(pinned data as a compatibility event); Design 75 (bridge, labels, names,
execution budgets, strict module listing).

## The problem

Rava already has exact time values (LIBRARY §5): `Instant` (nanoseconds on the
POSIX timeline), `Duration` (non-negative nanoseconds, with literals such as
`90 minutes`), `CivilTime`, `now(using: Clock)`, `elapsed`, `add duration`,
`civil time(value:)` and `calendar advance(from:, by:, using: CalendarContext)`.
Design 63 adds `Wait` and an opaque monotonic `Deadline`. A program still cannot:

- **measure how long something took** without reading the wall clock, which can
  jump when the machine's time is corrected;
- **pause** for a while, or **wake at a regular interval**;
- **convert** between an `Instant` and the civil time of a zone;
- **work with dates** without inventing a midnight: a birthday is a date, not a
  time;
- **write or read time as text**: a timestamp for a log, a date from a form;
- **know which time-zone data it runs on**, and when that data may change.

## Decisions

**1. One bundled module, `Rava.Time`, for everything about time beyond Core.**
A program that works with time lists and imports one module. It depends on
`Rava.String` (its text failures reuse `UnexpectedScalar`, Design 72) and on
`Rava.IO` (`Deadline`, Design 63), and exposes both (Design 75 decision 9): a
program that names those types lists and imports those modules too.

**2. Two clocks, never mixed.**

- **The calendar clock** gives an `Instant`, through the existing `now(using:
  Clock)`. It follows the machine's idea of the date and can jump.
- **The monotonic clock** only moves forward. It is read through a `Stopwatch`,
  a `Schedule` or Design 63's `Deadline`, all opaque. None of them converts to an
  `Instant`, and an `Instant` never converts to them: a program cannot mistake
  one for the other.

**3. Every clock reading needs the Clock grant; nothing else reads a clock.**
Operations that read a clock or wait take `using: Clock` and require the Clock
effect (R053). Calendar, date and text operations are pure: they never read a
clock and never consult the machine's time zone (R051). "Today" is always
`now` plus an explicit zone.

**4. Measuring: a stopwatch.**
`start stopwatch(using: clock)` reads the monotonic clock;
`elapsed time(of: watch, using: clock)` returns the exact `Duration` since then,
never negative.

**5. Waiting releases the task and can be cancelled.**
`wait(for: duration, using: clock)` pauses the calling task;
`wait until(deadline: d, using: clock)` pauses until a Design 63 deadline.

- Waiting releases execution capacity (Design 63 decision 5).
- A zero duration, or a deadline already passed, returns at once.
- A cancelled task stops waiting with `Cancelled`.
- A revoked Clock grant gives `Denied`, a missing monotonic clock `Unavailable`,
  and a duration beyond the host's qualified timer range `InvalidLimit`. There
  is no saturation into an unbounded wait.

**6. Regular wake-ups: a schedule, threaded as a value.**
`start schedule(every: 1 minute, missed: MissedTicks.Skip, using: clock)`
returns a `Schedule` whose first tick is one interval after the call.
`wait for next tick(of: schedule, using: clock)` waits for the next tick and
returns a `Tick`: the updated schedule and how many ticks were `missed`. The
program keeps the schedule in its `repeat` state; there is no hidden background
timer. When the program falls behind:

- `MissedTicks.Skip` waits for the next future tick and reports how many were
  skipped;
- `MissedTicks.Burst` returns at once for each missed tick until it has caught
  up.

A zero interval is `InvalidLimit`.

**7. Converting between instants and civil time names the zone and its
policies.**
`as instant(value: civil, using: context)` and
`as civil time(value: instant, using: context)` follow Core's `as` conversions.
The `CalendarContext` (LIBRARY §5) states the zone, the data version and the gap,
overlap and month-end policies, so the same inputs always give the same result.
`calendar context(zone:, gap:, overlap:, month_end:)` builds one with the pinned
data version and checks the zone, so a program does not spell the version string
by hand.

**8. A date is its own value.**
`CivilDate` holds a year, month and day, with no time and no zone. It comes from:

- `civil date(value: "2026-09-26")`;
- `make civil date(year:, month:, day:)`;
- `date part(of: civil time)`.

Dates support equality and order. (Open: Design 75 decision 6 gives closed
types no order; see the open conflict there. An order by the stored ISO text
would also be wrong before year 1: `-0002-01-01` sorts after `-0001-01-01`.)
`weekday(of:)` gives a `Weekday`.
`days between(from:, to:)` gives a signed `Int`.
`advance date(from:, months:, days:, month_end:)` moves by calendar months and
days under an explicit month-end policy.

**9. Time as text: unambiguous formats only, in both directions.**

| Text form | Example | Operations |
| --- | --- | --- |
| RFC 3339 instant, UTC, shortest exact fraction | `2026-09-26T01:40:44.067Z` | `render instant(value:)` and `parse instant(from:)`; parsing accepts any offset and converts to the instant |
| ISO 8601 civil time, no zone | `2026-09-26T09:30:00` | `render civil time(value:)`; Core's `civil time(value:)` parses |
| ISO 8601 civil date | `2026-09-26` | `render civil date(value:)`; `civil date(value:)` parses |
| Rava duration words | `1 hour 30 minutes` | `render duration(value:)` and `parse duration(from:)` |

Durations are written the way Rava source writes them (R050): units from
weeks down to nanoseconds, largest first, zero units omitted, singular for 1 and
`0 seconds` for zero. `parse duration` accepts any sum of such terms, in any
order, with one space between the number and its unit, as in source.

Parsing rejects a second numbered 60 (R051) with `LeapSecond`, a value outside
the representable range with `OutOfRange`, and anything else with `Unexpected`
at the first scalar that does not fit, as Design 72's number parsing does.
Localized forms such as "26 September 2026" are not in this cut (see below).

**10. Time-zone data is pinned, versioned and changed on purpose.**
The toolchain carries exactly one time-zone data release, today `jiff-tzdb-0.1.8`
with IANA 2026c, recorded in project locks as `time_data`. Changing
it follows Design 52's rule for pinned data:

- it is a recorded compatibility event, in its own commit, with the list of zones
  whose rules changed;
- locks report `E_LOCK_STALE` until `rava lock` is run;
- a `CalendarContext` naming another version is `UnknownVersion`, never
  silently reinterpreted.

`time data version()` returns the pinned version, the value
`calendar context` puts in the context.

**11. Costs.** Every operation takes constant time, except the text operations,
which are linear in the text, and zone conversion, which is logarithmic in the
zone's number of transitions. The operations need no work guard (Design 75
decision 5). A wait's time is spent waiting, not working, and it counts no
execution steps while paused.

## Shape

`Rava.Time`, bridge kernels in a new provisional block (Design 75 decision 2)
after the highest assigned code, 291:

| Operation | Result | Effects |
| --- | --- | --- |
| `start stopwatch(using: Clock)` | `Outcome of Stopwatch because TimerIssue` | Clock |
| `elapsed time(of: Stopwatch, using: Clock)` | `Outcome of Duration because TimerIssue` | Clock |
| `wait(for: Duration, using: Clock)` | `Outcome of Unit because TimerIssue` | Clock |
| `wait until(deadline: Deadline, using: Clock)` | `Outcome of Unit because TimerIssue` | Clock |
| `start schedule(every: Duration, missed: MissedTicks, using: Clock)` | `Outcome of Schedule because TimerIssue` | Clock |
| `wait for next tick(of: Schedule, using: Clock)` | `Outcome of Tick because TimerIssue` | Clock |
| `calendar context(zone: String, gap: GapPolicy, overlap: OverlapPolicy, month_end: MonthEndPolicy)` | `Outcome of CalendarContext because CalendarIssue` | — |
| `time data version()` | `String` | — (ordinary Rava) |
| `as civil time(value: Instant, using: CalendarContext)` | `Outcome of CivilTime because CalendarIssue` | — |
| `as instant(value: CivilTime, using: CalendarContext)` | `Outcome of Instant because CalendarIssue` | — |
| `civil date(value: String)` | `Outcome of CivilDate because CalendarIssue` | — |
| `make civil date(year: Int, month: Nat, day: Nat)` | `Outcome of CivilDate because CalendarIssue` | — |
| `date part(of: CivilTime)` | `CivilDate` | — |
| `civil parts(of: CivilTime)` | `CivilParts` | — |
| `date parts(of: CivilDate)` | `DateParts` | — |
| `weekday(of: CivilDate)` | `Weekday` | — |
| `days between(from: CivilDate, to: CivilDate)` | `Int` | — |
| `advance date(from: CivilDate, months: Int, days: Int, month_end: MonthEndPolicy)` | `Outcome of CivilDate because CalendarIssue` | — |
| `render instant(value: Instant)` | `String` | — |
| `parse instant(from: String)` | `Outcome of Instant because TimeTextIssue` | — |
| `render civil time(value: CivilTime)` | `String` | — |
| `render civil date(value: CivilDate)` | `String` | — |
| `render duration(value: Duration)` | `String` | — |
| `parse duration(from: String)` | `Outcome of Duration because TimeTextIssue` | — |

```rava
public type TimerIssue is either
  Denied
  or Unavailable
  or Cancelled
  or InvalidLimit

public type MissedTicks is either
  Skip
  or Burst

public type Tick has
  schedule of Schedule
  and missed of Nat

public type DateParts has
  year of Int
  and month of Nat
  and day of Nat

public type CivilParts has
  year of Int
  and month of Nat
  and day of Nat
  and hour of Nat
  and minute of Nat
  and second of Nat
  and nanosecond of Nat

public type Weekday is either
  Monday
  or Tuesday
  or Wednesday
  or Thursday
  or Friday
  or Saturday
  or Sunday

public type TimeTextIssue is either
  Unexpected with Strings.UnexpectedScalar
  or LeapSecond
  or OutOfRange
```

`Stopwatch` and `Schedule` are `managed` opaque types (Design 75 decision 6):
a monotonic reading with its host clock-domain identity, and for a schedule also
the interval and the policy. Like Design 63's `Deadline`, they cannot be
constructed, projected, serialized or compared by source; a value used on
another host or clock domain is `Denied`. `CivilDate` is a `tagged root` opaque
type holding its canonical ISO text; it supports equality and order (open
conflict with Design 75 decision 6, as decision 8 notes). Failures of
the pure date operations reuse Core's `CalendarIssue` (an impossible date such as
`2026-02-30` is `InvalidCivilTime`, a year outside −9999..9999 is `OutOfRange`).

## Examples

The examples were first type-checked against a stand-in package whose `Rava.Time` had the
signatures above and placeholder bodies.

Measuring and reporting a duration, with a `build summary()` that returns the
report text:

```rava
domain Nightly
import Rava.Time as Times

def timed summary(using clock of Clock) ret Outcome of String because Times.TimerIssue requires [Clock] =
  let watch be call Times.start stopwatch(using: clock)?
  let total be call build summary()
  let took be call Times.elapsed time(of: watch, using: clock)?
  return perfect with call concatenate(left: total, right: call Times.render duration(value: took))
```

With a summary that takes ninety seconds, the text ends in `1 minute 30 seconds`.

A job that runs every minute and never piles up:

```rava
def run every minute(times count of Int, using clock of Clock) ret Outcome of Int because Times.TimerIssue requires [Clock] =
  let ticker be call Times.start schedule(every: 1 minute, missed: Times.MissedTicks.Skip, using: clock)?
  let done be repeat with state be (ticker, 0)
    when state.right >= count
      is true then
        finish with perfect with state.right
      is false then
        let tick be call Times.wait for next tick(of: state.left, using: clock)?
        next with (tick.schedule, state.right + 1)
  return done
```

The next business meeting in Lisbon, as an instant:

```rava
def meeting instant(on day of Times.CivilDate) ret Outcome of Instant because CalendarIssue =
  let lisbon be call Times.calendar context(zone: "Europe/Lisbon", gap: GapPolicy.Later, overlap: OverlapPolicy.Earlier, month_end: MonthEndPolicy.Constrain)?
  let start be call civil time(value: call concatenate(left: call Times.render civil date(value: day), right: "T09:30:00"))?
  return call Times.as instant(value: start, using: lisbon)
```

`civil date(value: "2026-09-26")` is a `Saturday`; `days between` it and
`2026-12-25` is 90; `advance date` of `2026-01-31` by one month is `2026-02-28`
under `Constrain` and `MonthEnd` under `Reject`.

## Deliberately not in this cut

- **Localized formats** ("26 September 2026", weekday names in other languages).
  They need locale data (CLDR), a separate download and design.
- **Calendar schedules** ("every Monday at 09:00 in Lisbon"). Today a program
  computes the next occurrence with `advance date` and `as instant`, then
  `wait until`. A schedule language is a separate design.
- **ISO 8601 duration text** (`PT1H30M`). The Rava word form is the one text
  form in this cut; the ISO form can be added as its own operation later
  (Design 75 decision 10).
- **Other calendars and leap-second timescales** (R051).
- **Reading the machine's time zone.** A program names its zone.

## Changes to earlier records

The `Rava.Time` section of STANDARD-LIBRARY.md (item 2) is written; items 1 and 3 are not yet
made:

1. **LIBRARY §5**: a paragraph pointing to `Rava.Time` for stopwatches, waits,
   schedules, dates, zone conversion and time text.
2. **STANDARD-LIBRARY.md**: the `Rava.Time` section, with the text formats of
   decision 9 and the update policy of decision 10.
3. **Design 52 and LIBRARY §5**: the time-zone data follows decision 10's
   compatibility rule, stated beside the Unicode rule.

## Consequences

| Location | Change |
| --- | --- |
| `stdlib/Rava/Time.rava`, `stdlib/modules.json` | The module, depending on and exposing `Rava.String` and `Rava.IO`. |
| `stdlib/bridge-signatures.json` | 23 kernel entries in a provisional block from 292; `time data version` is ordinary Rava. |
| `crates/rava-runtime`, `crates/rava-host` | Monotonic clock reads and cancellable timer waits through the host, with the Clock grant checked on every call; zone conversion, dates and text through the pinned `jiff`. |
| `crates/rava-reference` | The same kernels; waits use the host's clock, and the deterministic test host advances a virtual clock at once. |
| Test host | Explicit monotonic and calendar readings, revocation, cancellation during a wait, and a virtual clock for schedules. |
| Docs | The `Rava.Time` reference and a guide page on the two clocks. |

## Tests

1. **Two clocks (2, 3).** A stopwatch never goes backwards when the test host
   moves the calendar clock back; no operation converts between the two domains;
   the pure operations have no Clock effect, checked statically.
2. **Waits (5).** Zero and past-deadline waits return at once; a cancelled task
   returns `Cancelled` promptly; a revoked grant `Denied`; an over-range duration
   `InvalidLimit`; a waiting task consumes no execution steps.
3. **Schedules (6).** On the virtual clock, `Skip` and `Burst` give the stated
   `missed` counts after a stall of 3.5 intervals; ten ticks take exactly ten
   intervals.
4. **Zones (7, 10).** Lisbon's gap (2026-03-29 01:30) and overlap (2026-10-25
   01:30) under each policy; an unknown zone and an unknown data version are
   refused; `calendar context` carries `time data version()`.
5. **Dates (8).** Weekdays of known dates; `days between` across leap years;
   `advance date` at month ends under both policies; impossible dates refused.
6. **Text (9).** Round trips of instants, civil times, dates and durations;
   RFC 3339 offsets converted exactly; second 60 is `LeapSecond`; the first bad
   scalar is reported; `render duration` of `90 minutes` is `1 hour 30 minutes`.
7. **Budgets (11).** No operation reports a work fault; text operations are
   linear, measured on 1 MiB inputs of repeated terms.
