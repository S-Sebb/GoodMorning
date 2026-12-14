# Helper inputs

Every write helper takes one JSON object via `--input-stdin` with a quoted heredoc (`<<'JSON'`) or `--input-json '…'`. Code rejects unknown fields and invalid values with `invalid_input: …` naming the fix. Never read `src/`, `scripts/` or `tests/`, and never make probe writes to test formats. All writes except `memory --write` require `--session SESSION --request-key STABLE_KEY`. Examples below are tested against the real helpers.

- **Uncertain outcomes:** if a write is interrupted or returns `outcome_unknown`, inspect the target record/receipt before retrying with the **exact same `--request-key` and input** — never replay an uncertain mutation with a new key.
- **Pagination:** list/search helpers return 7 items per page by default; always follow `next_after` (`--after`) or `next_offset` (`--offset`) before treating results as complete.

## Capture: `workflow --capture todo|eureka`

Fields: `raw` (required, verbatim), `summary` (imperative title), `context` (request as agreed), `project`, `review_after` (`YYYY-MM-DD`). Ideas only: `questions` (<=12). TODO only: `task` (TASK below) and `also` (1–4 sibling TASKs, each with `title`). Never send `kind`; unclear TODOs get a native `question` before capture, not saved `questions`.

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

```json workflow --capture todo
{"raw":"Go to the gym every 2 days from my last session, chase if I miss, max 3 times a week, ask nightly",
 "summary":"Go to the gym",
 "task":{"title":"Go to the gym","detail":"","timezone":"Europe/London",
  "repeat":{"interval_days":2,"start":"2026-10-13","anchor":"last_completion",
            "miss_policy":"chase","weekly_cap":3,"nightly":"always"},
  "habit":true,"time_of_day":"evening",
  "display":{
   "en":{"morning":{"title":"Go to the gym","detail":""},"schedule":"Gym"},
   "zh":{"morning":{"title":"去健身房","detail":""},"schedule":"去健身房"}}}}
```

```json workflow --capture eureka
{"raw":"What if the weekly page showed a mood line?","context":"Idea only; no work requested."}
```

## TASK fields

All optional except `title` on a new task. Unset strings/dates use `""`; unset `repeat`/`when` use `null`. Routing and wording rules: `docs/tasks.md`.

| Field | Value |
|---|---|
| `title` | Imperative in website language, <=600 chars |
| `detail` | 0–2 grounded user-facing sentences, or `""` |
| `extra` | Secretary notes for next time, <=2000 chars |
| `kind` | `""` (action), `nudge`, `errand`, or `reference` |
| `trigger` | Reference notes only: situation that recalls it |
| `project`, `optional`, `priority` | Text; boolean; `""`, `high`, `normal`, or `low` |
| `status` | `open`, `partial`, `blocked`, `done`, `cancelled` |
| `planned_date` | Agreed workday (`YYYY-MM-DD`) |
| `due_date`, `due_soft` | Deadline day; `true` for a soft project target |
| `due_at` | ISO timestamp with offset (needs `timezone`) |
| `defer_until` | First day the work may start |
| `timezone` | IANA zone (required with `repeat`, `when`, `due_at`) |
| `repeat` | `{"start":DATE}` + one of `weekdays` (0=Mon..6=Sun), `monthdays` (1–31; optional `every_months` 1–24), `interval_days` (1–366), `dates`, or `event_subject` (`offset_days` -14..0); optional `until`, `exclude`, `include`. On `interval_days`/`weekdays` actions, also optional `anchor` (`fixed`/`last_completion`), `miss_policy` (`fixed`/`chase`), `weekly_cap` (1–7/`null`), `nightly` (`due_only`/`always`). Not with `planned_date` |
| `habit` | Boolean on repeating actions (`kind:""` with `repeat`). Auto-`true` when flexible `repeat` options are set; set `true` for fixed personal habits/wellness routines |
| `when` | `morning_before` (`"HH:MM"`), `unless_experiment_plan`, `unless_timed_plan`, `planned_task_id` |
| `time_of_day` | `"HH:MM"` (24h), `"morning"`, `"afternoon"`, `"evening"`, or `""` (orders/labels list only; no alert) |
| `follow_up` | `""` or `until-done` (one-off action only) |
| `after` | `task_…` (or migrated `cu_…`) ID this undated step waits for |
| `work_kind` | `""` or `experiment` |
| `notice` | `{"morning":N,"evening":N,"early":BOOL}`, any subset; dated actions only |
| `display` | DISPLAY below (never send `source`; code adds it) |

**DISPLAY:** `{"en":{"morning":{"title","detail"},"evening":{"title","detail"},"schedule":TEXT},"zh":{…}}`. Both `en` and `zh`; `morning` and `schedule` required, `evening` optional. Single-line text: titles <=120, details <=240 (or `""`), schedule <=40. No relative day words (`today`, `tomorrow`, `今天`, `明天`…; `tonight` allowed in `evening`).

## `task --add` and `task --capture-draft`

`task --add` takes TODO capture fields above. `task --capture-draft` saves an unknown-time appointment: `raw`, optional `summary`/`context`/`project`, and `draft` (`title`, `date`, `timezone`, `location`, `detail`, `confirmed_day`, `state` in `tentative`/`needs-details`/`ready-for-confirmation` [default `needs-details`], `event`, `repeat` [`{"weekdays":[…],"start":DATE,"until"?,"exclude"?}`, `start == date`, confirmed day only], `notice` [`morning`/`evening`], `extra`, `display`).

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

## `task --update` and `task --report`

- `task --update ID --expect-revision REV`: changed TASK (or with `--draft`, draft) fields only. Add `"confirmed_completion":true` for `done`.
- `task --report ID --date DATE --expect-revision REV`: one day of a dated or repeating task/habit (`status`, optional `detail`, `"confirmed_completion":true` for `done`). Add `--actual` for an off-plan actual day (not future).

```json task --update
{"planned_date":"2026-10-23","notice":{"morning":1}}
```

```json task --report
{"status":"done","detail":"Finished before lunch.","confirmed_completion":true}
```

## `inbox --append` and `inbox --update`

- `inbox --append ID`: `{"detail":"…"}` (adds follow-up wording, sets `needs_review`).
- `inbox --update ID --expect-revision REV`: `summary`, `context`, `project`, `questions` (ideas only), `status` (`pending`/`confirmed`/`done`), `reviewed`, `review_after`, `confirmed_completion`.

```json inbox --append
{"detail":"Also film the stretching warm-up."}
```

```json inbox --update
{"summary":"Weekly mood line","reviewed":true}
```

## Memory: `memory --write`

Command: `python scripts/goodmorning.py memory --secretary-dir RUNTIME --write --expect-revision N --session SESSION --input-stdin`
**Do NOT pass `--request-key` to `memory`** (it is revision-checked, not request-keyed).
Send only changed top-level parts (`life`, `likes`, `lately`, `projects`), NOT wrapped in `"note"`, each rewritten whole (`""` clears a section; `null` drops a project). Limits: 500 chars/project, 8 projects max, 4,000 chars total.

```json memory --write
{"life":"You have a dog, Mochi, and head home early after work to walk him.","lately":"Night shifts all this week."}
```

```json memory --write
{"projects":{"Atlas":"Your comparison study with two agreed baselines. The methods are half written; the figure comes next, for the design review on 14 Nov.","Boreal":null}}
```

## Project rename: `task --rename-project`

Renames a project across all to-dos, captures and its memory entry together (even while memory is off). Fails with `project_exists` if both names have memory entries (ask whether to merge first).

```json task --rename-project
{"from":"Atlas","to":"Atlas comparison study"}
```

## Website settings: `settings`

Command: `python scripts/goodmorning.py settings --secretary-dir RUNTIME --session SESSION --request-key KEY --input-stdin`
Takes one change per call: `{"setting":NAME,"value":VALUE}` (behavior & wording rules: `docs/settings.md`).

- `avatar`: `f1`, `f2`, `m1`, `m2`, or `custom` (after upload).
- `avatar_upload`: `{"variant":"day|night|profile","source":PATH}` (PATH attached to this message).
- `location`: city/place (e.g. `London, GB`, `Tokyo, JP`, `Shanghai, CN`, `Hangzhou, Zhejiang, CN`) — updates `city`, `region`, and `timezone` together.
- `language`: `en`, `zh-CN`; `style`: `soft`, `pixel`; `widget_theme`: `clock`, `phone`, `day`, `night`.
- `day_scheme`: `classic`, `warm`, `morning-sky`, `first-light`, `grass-block`, `picnic`.
- `night_scheme`: `classic`, `starry`, `city-lights`, `midnight-violet`, `grass-block`, `picnic`.
- `notifications`: only changed keys from `briefing`, `waiting`, `chat`, `events`, `gm`, `gn` (bool), `gm_time`, `gn_time` (`"HH:MM"`), `lead` (`5`, `10`, `15`, `30`, `60`).
- `notifications_here`: `"off"`; `device_notifications_off` / `unlink_phone`: device/phone name as user says it.
- `link_phone`: 8-char code typed by user in their message/answer; `sign_out`: `true`.
- `open`: `appearance`, `notifications`, `phones`, `account`, `password`, `avatar`, `location`, `download`.

```json settings
{"setting":"location","value":"Tokyo, JP"}
```

```json settings
{"setting":"night_scheme","value":"city-lights"}
```

```json settings
{"setting":"notifications","value":{"gm":true,"gm_time":"07:30"}}
```

```json settings
{"setting":"unlink_phone","value":"Pixel 8"}
```

## Daily history: `daily --date DATE --amend --expect HASH`

Read the current hash first with `daily --date DATE --show`. Fields: `append` / `replace` (maps section names `weather`, `news`, `schedule`, `feedback`, `progress` to line lists; omitted sections stay untouched), `tasks` (compatibility legacy checklist groups `must-do`, `nice-to-do`, `flexible` with `{"text":"…","ref":"ib_…"}`), `complete` (exact task IDs from `--show`, requires `"confirmed_completion":true`). Never alters snapshots or marks gm/gn.

```json daily --amend
{"append":{"feedback":["User reports the outline is blocked."]}}
```

## Other writes

- `task --adopt`, `task --convert`: `docs/tasks.md`.
- Calendar (`calendar --add`/`--update`/`--cancel`/`--import-json`): `docs/calendar.md`.
- Profile fields (names, tone, city, anime/games/stocks/holidays/birthday/gender/weekly letter): no helper — edit only that `key: "value"` line in `RUNTIME/profile.md` (`""` clears), then read the line back (`docs/integrations.md`).
