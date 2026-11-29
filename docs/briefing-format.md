# Browser-native briefing format

Read `docs/item-taxonomy.md`. New canonical editions use JSON **v2**. Existing v1
archives and already-published legacy previews remain readable without rewriting
them; legacy section/checklist rules do not govern new tasks.

## Document and sections

Required root keys: `v:2`, `greeting`, `opening`, `sections`. Optional: `lang`
(selected language tag), and `closing` in editions saved before #372 (new ones
have none and the page no longer shows it). No other keys. Strings are plain UTF-8 text, not
Markdown/HTML; no fences, duplicate keys, comments, trailing commas or NaN.
The filename supplies date/edition; do not repeat internal IDs in visible prose.

In both editions `greeting` is the page's big headline: one line naming the
one or two things that matter most (morning: today's deadline, first appointment
or weather extreme; evening: tomorrow's clash, first appointment, deadline or
weather extreme, or what the user finished today), at most 60 characters in
English or 30 in Chinese, never a hello, memory or filler. `opening` is the
one-line hello above it in the saved tone (at most 80 characters in English or
40 in Chinese), the only place for the user's name; it repeats nothing from the
headline. Code rejects a longer or multi-line headline or hello, and one naming
weather when no weather card was published or clearly contradicting the cards'
data (rain or snow no hour shows, an all-day "dry" or "no rain" before forecast
rain, a temperature outside the shown range, sunny, stormy, warm or cool against
the outlook), when the edition is saved; editions saved earlier keep the old 350-character limits.

Each section is `[type,blocks,note?,title?]`. Omit trailing optional fields.
Types: `schedule`, `tasks`, `attention`, `today`, `weather`, `news`, plus the
optional evening sections, the weekly `letter` and a celebration day's
`celebration` (first, before the defaults). Blocks are
nonempty. Morning defaults to Weather, News, Schedule, Tasks, Reminders in that fixed order;
evening defaults to Today, Weather tomorrow, Schedule, Tasks, Reminders. A quiet evening
(no Today outcome cards and nothing reported) has no Today section: code skips it, and an evening
Tasks or Reminders read with 0 rows. Omit empty optional sections. A material failed retrieval is unavailable, not an empty/free day.
Override section titles for the selected language or a different news window;
published titles must match the saved browser plan. New v2 editions have no
section notes: the note stays `""` (code drops any other text), and the page no longer
shows the notes of older editions.

## Source-linked blocks

`task --briefing gm|gn --date DATE` returns normalized rows and ready-made `blocks`.
Copy nonempty blocks; follow each returned `next_offset` with the same date/edition.
Add grounded explanations without changing source identity, revision, date/status.
Briefings make no task writes: records are shaped in the conversation that
received the request. Use clear, informative prose in the confirmed tone. Code
fills row titles and details from each item's saved `display` wording; copy them.
Only rows the read lists in `fallback` (no fresh saved wording) may be reworded for
the page: a vague title as a clear imperative with the same meaning, a detail
shortened, keeping code labels and dropping the secretary's own notes. Never add
facts. Title and detail are not part of source validation.

- `["actions",[[task_id,revision,occurrence_id,date,status,title,detail],...]]`:
  only in Tasks or Today. Empty occurrence/date means no agreed workday. Date is
  ISO `YYYY-MM-DD`; status is open, partial, blocked or user-confirmed done.
  Code groups cards by workday, then by project, lifting a shared due target to
  the project heading. Keep source order inside each project so relevance stays
  deterministic. IDs/dates/status/revisions must match the code rows exactly;
  details may be clarified for display (they are not part of source validation)
  but must never repeat the title or restate project/due text code already shows.
  Titles must be imperative, specific, free of filler openers or trailing periods,
  and free of project prefixes (the project heading already shows the project).
  Leave detail empty when no grounded why/state exists. Material vagueness means a
  missing object, filler opener, non-imperative title or `etc.` fog — not mere punctuation.
  A project's memory entry (`projects` on the receipt) may shape wording only;
  facts, steps, dates and progress come from the read.
- `["events",[[event_or_draft_id,revision,date,time,title,place,preparation],...]]`:
  only in Schedule. Code supplies saved events and confirmed TBC drafts;
  retain timezone in adjacent prose and actual dates.
  Preparation is concise attendee requirements only, never meeting-invitation
  boilerplate (join instructions, Meeting IDs, help/meeting-options links,
  system references or privacy footers). Join via the original invitation.
- `["decisions",[[entry_draft_or_calendar_id,revision,title,detail],...]]`: only in Reminders.
  These are actual pending questions, unreviewed material or due reviews.
  Code already humanizes calendar times (`Fri 23 Oct 11:00–12:00`) and uses
  `Canceled:`/`Updated:` prefixes instead of raw ISO/status dumps. Keep titles
  exact; details may be clarified for display but must stay grounded in the
  returned source/time; never paste raw timestamps.

IDs/revisions are hidden data references, never visible titles. One actionable
card per occurrence; Today may separately report its historical outcome. A task
deadline does not assign a workday; showing work never schedules or executes it.
V2 never uses legacy `tasks`, `flexible` or `agenda` blocks for live work/events.
Publish/save checks current sources, pinned windows and ownership. On a source
conflict, reread affected records; never infer progress or alter immutable sections.

## Other blocks

- `["p",text,sources?]`: paragraph; optional sources are `[[label,url],...]`.
- `["list",[text,...]]`: ordinary bullets, not hidden task completion cards.
- `["table",[column,...],[[cell,...],...]]`: reported progress or extra metadata;
  every cell is text and each row exactly matches its columns. Do not replace
  linked action/event blocks with unverified prose tables.
- `["weather",[[type,value,detail,label?],...],frame?]`: temperature, precipitation,
  applicable warning, then air, with no duplicates. The morning Weather step
  publishes `["weather",[[type,detail],...]]`; code fills each value from the
  weather read when the section is published, in the website language: the
  page's headline from the frame (for example `11° – Today's high · low 9°`), or without
  hourly data the read's own figures (`10°C (9–11°C)`, `51% – Rain likely`,
  `54 – Moderate`). Missing or failed AQI is `Unavailable`, never good air; a
  warning carries no value. Detail is the model's short advice: what to wear on
  temperature, rain, snow and umbrella advice only on precipitation, health
  advice on air, with no temperatures, percentages or AQI numbers.
  Unknown AQI is not good air; an unknown warning is not proof of no warning.
  Older editions keep their model-written values and optional label.
  `frame` is the weather read's hourly forecast; code attaches it when the
  section is published, and the page draws charts and headlines from it. Its
  `as_of` gives the forecast and AQI times as `[HH:MM, stale]` (AQI null when
  unavailable); each card shows its source and that time, and a stale copy says
  it could not refresh. Never write or copy it.
- `["outlook",low,high,icon,sky,compare,alert,bring]`: the evening's Weather
  tomorrow card, copied from the weather read's `outlook`. Publish the
  placeholder `[["outlook"]]` alone in that section; code fills it, and the page
  writes every fact in the website language. Its optional ninth field is
  tomorrow's hourly weather frame, saved by code with the card so the page charts
  the hours the card sums up; without it the card shows only the range.
- `["letter",week,counts]`: only, and alone, in the `letter` section; code
  builds it when the weekly letter is published (`docs/weekly-letters.md`).
  `counts` is `[finished, habits, ideas]`, or null when the letter could not be
  written. Never write or copy it.
- `["celebration",items,wish,secretary_name]`: only, and alone, in the
  `celebration` section; code builds it when the celebration position is
  published (`docs/celebrations.md`). Items are `["birthday"]`,
  `["holiday",KEY,[COUNTRY,...]]`, `["days",100,FIRST_DAY]`, `["years",N,FIRST_DAY]` or `["tasks",MILESTONE,TOTAL]`;
  the page words them. Never write or copy it.
- `["news",category,[[headline,summary,sources],...],country?]`: retain every
  selected story and all citations. Sources are nonempty `[[label,url],...]` with
  absolute HTTP(S) URLs and no credentials. Country is an optional uppercase
  two-letter code, independent of translated category. Keep assessments out of the
  reported summary. Default news title is the job's as-of time; override
  titles for other windows/languages.

Use JSON double quotes. Limits: 150,000 UTF-8 bytes, 1–80 sections, 1–100 blocks
per section, 200 rows/items per block and 16 sources per paragraph/story.
Greeting/opening: 350 characters; note/closing: 600; headings: 200; titles: 600;
details/paragraphs/cells: 5,000; URLs: 2,000. Split content rather than clipping
facts; material limit failures stay visible. Partial zero-section documents exist
only as unfinished previews, never saved editions.

## Save once

Browser jobs use `job prepare`, immediate `init`, then the next `publish`/`skip`
and `finish`. Code assembles the cumulative JSON and binds it to the owning job,
session/date. Do not create an agent-owned cumulative draft or save separately.
Validation precedes writes; check the receipt. Ordinary amendments preserve
original snapshots. Full replacement requires explicit authorization; browser
regeneration uses its owning job.
Unknown/interrupted saves require inspection before retry, not blind replay.
No Markdown, card, presentation or HTML copies. Return the browser link.
