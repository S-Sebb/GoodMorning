# Helper inputs

Every write helper takes one JSON object: `--input-stdin` with a quoted heredoc
(`<<'JSON'`), or `--input-json '…'`. This page is the complete input contract.
Code rejects unknown fields and invalid values with an `invalid_input: …` message
that names the fix. Never read source code or tests to learn an input format; if
a rejection is unclear, fix what its message names, then report the failure.
Every write also needs the actual `--session` and a stable `--request-key`.
Examples are tested against the real helpers.

## Capture: `workflow --capture todo|eureka`

Fields: `raw` (required, the user's words verbatim), `summary` (revised title),
`context` (the request as agreed), `project`, `review_after` (YYYY-MM-DD). Ideas
only: `questions` (at most 12 open questions). TODO only: `task` (TASK, below) and
`also` (1–4 sibling TASKs, each with its own `title`). Never send `kind`; an
unclear TODO gets a native question before capture, not saved `questions`.

```json workflow --capture todo
{"raw":"Add new todo, record muscle training at home videos for my mom.",
 "summary":"Record at-home muscle-training videos for Mom",
 "task":{"title":"Record at-home muscle-training videos for Mom","detail":"",
  "display":{
   "en":{"morning":{"title":"Record at-home muscle-training videos for Mom","detail":""},
         "schedule":"Training videos for Mom"},
   "zh":{"morning":{"title":"给妈妈录居家力量训练视频","detail":""},
         "schedule":"给妈妈录训练视频"}}}}
```

```json workflow --capture eureka
{"raw":"What if the weekly page showed a mood line?","context":"Idea only; no work requested."}
```

## TASK fields

All optional except `title` in a new task. Unset dates and text use `""`; unset
`repeat`/`when` use `null`. Category rules and wording are in `docs/item-taxonomy.md`.

| Field | Value |
|---|---|
| `title` | Imperative in the reply language (browser: website language), at most 600 characters |
| `detail` | 1–2 grounded sentences, or `""` |
| `extra` | Secretary's own notes for next time, at most 2000 characters |
| `kind` | `""` (action), `nudge`, `errand` or `reference` |
| `trigger` | Reference notes only: the situation that recalls it |
| `project`, `optional`, `priority` | Text; boolean; `""`, `high`, `normal` or `low` |
| `status` | `open`, `partial`, `blocked`, `done`, `cancelled` |
| `planned_date` | Agreed workday, YYYY-MM-DD |
| `due_date`, `due_soft` | Deadline day; `true` for a soft project target |
| `due_at` | ISO timestamp with offset; needs `timezone` |
| `defer_until` | First day the work may start |
| `timezone` | IANA zone; required with `repeat`, `when` or `due_at` |
| `repeat` | `{"start":DATE}` plus exactly one of `weekdays` (0=Monday..6=Sunday), `monthdays` (1–31; a day the month lacks falls on its last day; optional `every_months` 1–24 counts months from `start`'s month), `interval_days` (1–366), `dates`, or `event_subject` (with `offset_days` -14..0); optional `until`, `exclude`, `include`. No `planned_date` alongside |
| `when` | `morning_before` (`"HH:MM"`), `unless_experiment_plan`, `unless_timed_plan`, `planned_task_id`, `custom_rule_id` |
| `time_of_day` | `"HH:MM"` (24-hour), `"morning"`, `"afternoon"` or `"evening"`; `""` for none. Orders and labels the day's to-do list only |
| `follow_up` | `""`, `until-done` (one-off) or `one-outstanding` (with `interval_days`) |
| `after` | `task_…` ID this undated step waits for |
| `work_kind` | `""` or `experiment` |
| `notice` | `{"morning":N,"evening":N,"early":BOOL}`, any subset; dated actions only |
| `display` | DISPLAY, below |

**DISPLAY**: `{"en":{"morning":{"title","detail"},"evening":{"title","detail"},"schedule":TEXT},"zh":{…}}`.
Both languages; `morning` and `schedule` required, `evening` optional. One-line
text: titles at most 120 characters, details at most 240 (may be `""`), schedule at most 40.
No relative day words (today, tomorrow, 今天, 明天…; evening may say "tonight").
Never send `source`; code adds it.

## `task --add` and `task --capture-draft`

`task --add` takes the TODO capture fields above. `task --capture-draft` saves an
unknown-time appointment: `raw`, optional `summary`/`context`/`project`, and
`draft` with `title`, `date`, `timezone`, `location`, `detail`, `confirmed_day`,
`state` (`tentative`, `needs-details`, `ready-for-confirmation`; a confirmed day is
`needs-details`, the default), `event`,
`repeat` (`{"weekdays":[…],"start":DATE,"until"?,"exclude"?}`, start equal to
`date`, confirmed day only), `notice` (`morning`/`evening`), `extra`, `display`.

```json task --add
{"raw":"Remind me to bring gym clothes on Tuesdays and Thursdays",
 "summary":"Bring gym clothes",
 "task":{"title":"Bring gym clothes","kind":"nudge","timezone":"Europe/London",
  "repeat":{"weekdays":[1,3],"start":"2026-10-20"}}}
```

```json task --capture-draft
{"raw":"Dentist on Thursday at Town Clinic, time not confirmed yet",
 "summary":"Dentist",
 "draft":{"title":"Dentist","date":"2026-10-22","timezone":"Europe/London",
  "location":"Town Clinic","confirmed_day":true}}
```

## `task --update ID --expect-revision REV`

Only the changed TASK (or, with `--draft`, draft) fields. Completion adds
`"confirmed_completion":true` after the user confirmed it. A repeating task is
completed one day at a time with `--report`.

```json task --update
{"planned_date":"2026-10-23","notice":{"morning":1}}
```

## `task --report ID --date DATE --expect-revision REV`

One day of a dated task: `status`, optional `detail`, and
`"confirmed_completion":true` for `done`. Add `--actual` when the user did it on
a day outside the plan; the date must not be in the future.

```json task --report
{"status":"done","detail":"Finished before lunch.","confirmed_completion":true}
```

## `inbox --append ID` and `inbox --update ID --expect-revision REV`

`--append` adds the user's follow-up wording: `{"detail":"…"}`. `--update` changes
`summary`, `context`, `project`, `questions` (ideas only), `status` (`pending`,
`confirmed`, `done`), `reviewed` (boolean), `review_after`, and
`confirmed_completion` (closing a TODO).

```json inbox --append
{"detail":"Also film the stretching warm-up."}
```

```json inbox --update
{"summary":"Weekly mood line","reviewed":true}
```

## `custom --add`, `custom --update ID`, `custom --report ID --date DATE`

A habit whose rhythm a fixed repeat cannot express. `--add` needs `title`,
`timezone` and `policy`, plus optional `detail`. `policy` has `base`
(`interval_days` or `weekdays`, with that field), `start`, `anchor` (`fixed`, or
`last_completion` to restart the gap from each finish), `miss_policy` (`chase`
daily or `fixed`), `weekly_cap` (1–7 per Monday–Sunday week, or `null`) and
`nightly` (`due_only` or `always`), plus optional `time_of_day` (as in TASK).
`--update` sends changed `title`, `detail`, `timezone`, `policy` (whole),
`status` or `time_of_day`. `--report` records a confirmed finish
on its actual day: `{"status":"done","confirmed_completion":true}` with optional
`detail`.

```json custom --add
{"title":"Go to the gym","detail":"","timezone":"Europe/London",
 "policy":{"base":"interval_days","interval_days":2,"start":"2026-10-13",
  "anchor":"last_completion","miss_policy":"chase","weekly_cap":3,"nightly":"always"}}
```

```json custom --update
{"time_of_day":"evening"}
```

```json custom --report
{"status":"done","confirmed_completion":true}
```

## Memory: `memory --write`

The note the secretary keeps about the user (`docs/workflows/secretary.md`,
*Memory*): any of `life`, `likes` and `lately`, each plain prose (line breaks
allowed), and `projects`, which maps a project's name (its to-dos' `project`
label) to its whole new entry, or to `null` to drop it. Send only the parts and
projects that change, each rewritten whole; `""` empties one. A project entry holds
at most 500 characters, the note keeps at most 8 projects, and the whole note with
its projects holds at most 4,000 characters. Names match ignoring case and spacing.
Instead of a request key, every write passes `--expect-revision N`; each receipt
returns the next revision, and an unchanged note returns `"saved": false`.

```json memory --write
{"life":"You have a dog, Mochi, and head home early after work to walk him.","lately":"Night shifts all this week."}
```

```json memory --write
{"projects":{"Atlas":"Your comparison study with two agreed baselines. The methods are half written; the figure comes next, for the design review on 14 Nov.","Boreal":null}}
```

## Project rename: `task --rename-project`

Renames a project on every to-do and capture that carries its label, and moves its
memory entry with them, in one call with a session and request key. It never starts an entry,
moves one while memory is off too, and leaves each to-do's `updated_at`. It fails with
`project_exists`, renaming nothing, when memory has entries under both names: ask
the user whether to merge them before anything else.

```json task --rename-project
{"from":"Atlas","to":"Atlas comparison study"}
```

## Website settings: `settings`

`settings --secretary-dir RUNTIME --session SESSION --request-key KEY --input-stdin`
takes one change, `{"setting":NAME,"value":VALUE}`, rules in
`docs/workflows/secretary.md` (*Website settings*). A retry with the same key
records nothing new; a different change needs a new key.

- `avatar`: `f1`, `f2`, `m1`, `m2` or `custom` (only after an upload). Saved at once.
- `avatar_upload`: `{"variant":"day|night|profile","source":PATH}`, PATH an image
  attached in this chat. Saved at once and selects the uploaded avatar.
- Applied by the chat page the user wrote from: `language` (`en`, `zh-CN`);
  `style` (`soft`, `pixel`); `day_scheme` (`classic`, `warm`, `morning-sky`,
  `first-light`, `grass-block`, `picnic`); `night_scheme` (`classic`, `starry`,
  `city-lights`, `midnight-violet`, `grass-block`, `picnic`); `widget_theme`
  (`clock`, `phone`, `day`, `night`); `notifications`, only the choices that
  change: `briefing`, `waiting`, `chat`, `events`, `gm`, `gn` (true/false),
  `gm_time`, `gn_time` (`"HH:MM"`), `lead` (5, 10, 15, 30 or 60 minutes);
  `notifications_here` (`"off"`); `device_notifications_off` and `unlink_phone`
  (the name as the user says it; case, spacing and a unique part are enough);
  `link_phone` (the app's code, only as the user typed it in their own message
  or answer); `sign_out` (`true`);
  `open` (`appearance`, `notifications`, `phones`, `account`, `password`,
  `avatar`, `download`) opens that pop-up or control.
- `link_phone`, `unlink_phone` and `sign_out` are never applied by the page: the
  card under the reply shows a button, and the user's tap confirms it
  (`"applies":"user_tap"`). `password` is always refused.
- Bound to the newest message the engine accepted, in the engine's own session
  (`OPENCODE_SESSION_ID`; `--session` counts only without it). If that message is
  still being delivered or interrupted a reply, nothing changes (`ask_again`):
  ask the user to ask again once this reply ends. From the phone's
  chat widget only the avatar, `language`, `device_notifications_off` and
  `unlink_phone` work, the last three each on the user's tap of a row and button
  in the widget (`"applies":"user_tap"`; others: `widget_source`; a device or
  phone must be named once in the message's own list, else `invalid_value`), an upload's
  PATH must be
  an image attached to that message, and a link code the user did not type is
  refused (`invalid_value`).

```json settings
{"setting":"night_scheme","value":"city-lights"}
```

```json settings
{"setting":"notifications","value":{"gm":true,"gm_time":"07:30"}}
```

```json settings
{"setting":"unlink_phone","value":"Pixel 8"}
```

## Website setup: `setup ask` and `setup answer`

Only a website Initialize chat's own session runs these (`docs/initialization.md`).
Each names the current step from the last receipt. `ask` takes a one-line `title`
(code builds the form; optional `clarify` lists 2–8 candidate answers for an
unclear one). `answer` takes `values` and, for each value, the user's own words
from this chat in `quotes`; region and timezone sent with a city need none.
Keeping or skipping sends `"values":{}` with one `quote`; a review may send
`"keep_all":true` instead.

```json setup answer
{"step":"secretary_name","values":{"secretary_name":"Pip"},"quotes":{"secretary_name":"call yourself Pip"}}
```

```json setup ask
{"step":"secretary_name","title":"What would you like to call me?"}
```

## Other inputs

- `task --adopt ENTRY` and `task --convert ID`: `docs/item-taxonomy.md` rules 6–7.
- Calendar events (`calendar --update`, `event`): `docs/calendar-pipeline.md`.
- `daily --amend`: `docs/workflow-helpers.md`.
- New-episode updates: `anime --source anilist|bangumi|myanimelist --check-account NAME` (or `--check-account LINK`, which picks the source) and
  `--search "TITLE"` only read; the profile lines they inform follow the rule
  below (`docs/workflows/secretary.md`, step 4).
- Game-sale updates: `games --check-account NAME` and `--search "TITLE" --country CC`
  only read; the same rule applies.
- Stock holdings: `stocks --search "NAME OR CODE"` and `--check "ENTRIES"` only
  read; the same rule applies.
- Profile fields (names, tone, city): no helper. Edit only that field's
  `key: "value"` line in `RUNTIME/profile.md`, quoted as in
  `templates/profile.template.md`, then read the line back.
