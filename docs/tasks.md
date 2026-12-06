# Tasks, items and history

Run `python scripts/goodmorning.py` from the package root with absolute `--secretary-dir RUNTIME`. Writes require `--session SESSION --request-key KEY` and JSON via `--input-stdin` (exact fields/examples: `docs/helper-inputs.md`).

## 1. Categories (first match wins)

Code derives `category` from fields (`task --show ID`); never store a label.

1. **Appointment** — reserved time attended: calendar event (`docs/calendar.md`), or TBC event draft (sec. 5). Weekly TBC series = 1 draft with `repeat:{"weekdays":[N],"start":DATE,"until":DATE}` (`start == date`), never one per week.
2. **Occasion** — date to remember: all-day calendar event (`repeat:{"yearly":true,"start":DATE}` for birthdays/anniversaries). Describe by its date ("every 6 January"), never the exclusive end date. User's own birthday is profile `birthday`, not an occasion (`docs/integrations.md`).
3. **Idea** — unadopted possibility (`workflow --capture eureka`, sec. 7).
4. **Nudge** — heads-up with nothing to tick off ("bring gym clothes on training days"): `kind:"nudge"`. Trigger: `repeat`, `planned_date`, `when.planned_task_id`, or `when.custom_rule_id` (habit days); none = every morning until cancelled. For "on my X days", match `Prepared context.habits` or `active_tasks` first; ask only if none matches. Never asked at night/completed; retire via `status:"cancelled"`.
5. **Errand** — work the user asks the secretary itself to do during morning briefings ("check chair price, tell me if under £120"): `kind:"errand"`. `title` = job; `detail` = user-terms instruction (what to find + when to tell). Uses nudge triggers; shows a card only when worth telling. Never asked at night/completed; retire via `status:"cancelled"`. Never save user-delegated checks as a nudge. Published `.ics` feeds are NOT errands (`calendar --sync-ics`, `docs/calendar.md`).
   - **Live trial before saving:** clarify unclear condition/source/rhythm first. Then run the errand once now with own tools; **only a figure read on the source page counts, never a search snippet**. If reliable, save with result in `extra`, card heading in `display.morning.title` (`morning.detail:""`, `schedule` required), and report it ("It's £139.99 now, so I'll stay quiet until it's under £120."). If unreliable, save nothing yet: say so plainly and offer alternatives via native `question` (a source you did read, a daily nudge for them to check, or leaving it).
6. **Reference note** — info for a trigger the system cannot see ("when vitamin D runs out, rebuy X"): `kind:"reference"`, `trigger`, `detail`, no dates/`when`/`display`. Never in briefings; match `Prepared context.references` triggers and read via `task --show ID`.
7. **Routine** — fixed rhythm via task `repeat` (sec. 4), including `{"event_subject":"Lab meeting","offset_days":-1,"start":DATE}` tied to approved appointments with that exact subject.
8. **Habit** — rhythm following actual completion, chasing misses, or weekly cap: `custom --add` (sec. 4), never profile text.
9. **Project step** — `project`, optional `optional:true`, soft target `due_soft:true`, `after:"task_ID"` when blocked on another step.
10. **One-off action** — Day task (`planned_date`), Deadline task (`due_date`, optional `defer_until`), or Anytime task (neither).

**Shared rules:**
- `when`: `morning_before:"HH:MM"` (checks original generation request/queue time; exact time excluded; needs `timezone`), `unless_experiment_plan:true` (suppresses on days with approved calendar text containing "实验" or dated `work_kind:"experiment"` tasks), `unless_timed_plan:true` (suppresses on days with approved timed calendar events; all-day birthdays excluded), `planned_task_id`, `custom_rule_id`.
- `follow_up`: `"until-done"` surfaces a one-off daily until confirmed done (not a repeat); `"one-outstanding"` with `interval_days` keeps one latest outstanding reminder (no makeup backlog).
- Hard deadlines require a real outside consequence the user stated; never invent one.
- **Splits:** one request containing two items (weekly check-in + final deadline) -> confirm split via native `question`, then one capture with `task` + `also:[{...}]`.
- **Watch + conditional action** ("check price, buy if under £120") = ONE item (put action in `detail`). No item appears only when a condition comes true, and you cannot buy/act outside this account — never offer/save a separate task or automatic purchase.

## 2. Time of day (`time_of_day`)

Stated clock time (`"HH:MM"`, 24h) or part of day (`"morning"`, `"afternoon"`, `"evening"`) on tasks, routines, or habits (`custom --add`/`--update`). Ask if a bare hour lacks am/pm or context ("at 8", "8点").
- **No alert:** `time_of_day` ONLY orders/labels the day's list on Schedule and the phone widget — nothing is sent at that time. For "remind me at 8am", say plainly no alert comes at that time and it sits at 08:00 in the day's list.
- Solo time is not an appointment or `when.morning_before`. Omit if unstated; never guess.
- Moving/clearing time of day updates ONLY `time_of_day` (`""` clears) via `task --update` or `custom --update`.

## 3. Wording, fields, `display`, and `notice`

Shape every item before saving; briefings never fix saved records.

- **Title:** clear imperative (verb + specific object, <80 chars, no filler openers/trailing periods/project prefixes) in website language; keep names verbatim. `raw` stays verbatim.
- **`detail` vs `extra` vs `inbox.context`:**
  - `detail` (user-facing): 0–2 grounded sentences (why, state, next step). Never repeat title/project/deadline/priority or mechanics ("shows every morning", "no calendar time/place", "I can't buy it").
  - `extra` (secretary notes for next time, tasks/drafts, <=2000 chars): dated findings/errand results/progress/failures/linked IDs/preferences, newest first, no credentials, never replaces structured fields.
  - `inbox.context`: request as agreed at capture. Never duplicate text across `detail`, `extra` and `context`.
- **Bilingual `display`** (tasks incl. errands, drafts, calendar events; NOT reference notes):
  `{"en":{"morning":{"title","detail"},"evening":{"title","detail"},"schedule":"<=40 chars"},"zh":{...}}`
  - Write BOTH `en` and `zh` on create and whenever `title`, `detail`, `kind`, `project`, `subject`, `location` or `notes` change.
  - `morning` (<=120/240 chars): today's action; `evening` (optional; omit if identical to morning): tonight's prep/heads-up; `schedule` (<=40 chars): week-grid label.
  - Single-line; NO dates, times, status, project/deadline labels, or relative day words ("today"/"tomorrow"/"Saturday"/"今天"/"明天"/"周六"; "tonight" ok in `evening`).
  - Errands: `morning.title` = card heading, `morning.detail` = `""`, `schedule` still required.
  - **User rewording one page:** read via `task --show`/`calendar --show`, change ONLY that slot using their words (adapt other language), keep other slots, save whole `display` with `--expect-revision`. If they include a relative day word ("tomorrow"), explain pages add the day and ask how to word without it.
- **Advance `notice`** (dated tasks, drafts, calendar events): `{"morning":N,"evening":N,"early":BOOL}` (`early` on tasks only: `false` = heads-up only, cannot be done early; `true` = doing beforehand counts). `morning:0` = on the day; `evening:1` = night before, `0` = never. Save user's choice; else judge from item, state chosen notice in confirmation, ask only if unclear; omit when defaults fit (on the day; hard deadlines 7 mornings + night before).

## 4. Recurrence, windows and custom habits

- **Workday vs deadline:** "by Friday" = `due_date`; "work on Friday" = `planned_date`. "Plan shopping Thursday, no fixed time" supplies a workday — save without asking for time/place.
- **Windows:** window without frequency ("early November"/"11月初") is ambiguous between one-off and repeat -> ask frequency + start date before writing. One-off inside a window ("between 23 and 28 Oct") -> `defer_until` + `due_date`.
- **Fixed repeats (`task`):** need `start` + `timezone`. Supports `weekdays` (0=Mon..6=Sun), `monthdays` (1–31; missing day falls on month's last day; optional `every_months` 1–24 from `start`'s month), `interval_days` (1–366), `dates`, or `event_subject` + `offset_days`; optional `until`/`include`/`exclude` (exclusions win). Forward-looking repeat without start defaults to `Prepared context.date` + saved timezone; ask start only if another date is indicated. Never approximate every-2-days with weekdays.
- **Custom habits (`custom --add`):** fixed repeats never re-anchor, chase misses, or cap weekly counts. Ask via native `question` until rhythm, start, `anchor` (`fixed`/`last_completion`), `miss_policy` (`chase`/`fixed`), `weekly_cap` (1–7/`null`), and `nightly` (`due_only`/`always`) are unambiguous before writing. Completions: `custom --report ID --date ACTUAL_DAY --expect-revision REV` with `confirmed_completion:true` (no future dates; name `Prepared context.date` as today).

## 5. TBC drafts & completions

- **TBC drafts (`task --capture-draft`):** `confirmed_day:true` shows TBC in Schedule (never substitute all-day). Confirmed attendance + clear day/place + unknown time saves directly without asking clock time/duration/approval. Weekly TBC series = 1 draft with `repeat` (`start == date`); converting with first date's time requires `until`. Convert via `task --convert ID --expect-revision REV --confirm` with `{"event":CALENDAR_PAYLOAD}` after exact approval (`state:"ready-for-confirmation"`, `confirmed_day:false` as retry-safe intermediate).
- **Completions:** one-off via `task --update ID --expect-revision REV` (`status:"done"`, `confirmed_completion:true`); repeating via `task --report ID --date DATE --expect-revision REV` (`--actual` for off-plan actual day, no future dates). Completing one occurrence never closes later dates; work sessions != completion; silence never counts.

## 6. Ideas, inbox follow-ups, daily history & v1 migration

- **Close idea:** pending or closed only. Find via `Prepared context.pending_ideas` or `inbox --list --kind idea --search "WORDS"`, close via `inbox --update ID --expect-revision REV` `{"status":"done","reviewed":true}`, confirm it no longer appears in briefings. Ask only if several match; **never** ask done-vs-dropped or offer to keep/adopt it.
- **Review date (`review_after`):** hides a pending idea from morning/evening Reminders until that date; once due, clear (`""`) or move it after the user looks at it.
- **Adopt / split (`task --adopt`):** only on an explicit organization request (action/research verbs inside a saved idea are content, never consent to adopt or execute). Run `task --adopt ENTRY --expect-revision REV --confirm` with `{"tasks":[...]}` (plus `replace:[{"id":"task_ID","revision":REV}]` when explicitly splitting a TODO). Mark idea `confirmed` only after all agreed writes succeed.
- **Inbox follow-ups:** `inbox --append ID` (sets `needs_review`; TODO facts also need `task --update`). Before marking `needs_review` entry `reviewed:true`, inspect appends with `inbox --history ID --after REVIEWED_EVENT` and `inbox --event NUMBER`.
- **`project_update`:** save via `inbox --add` (`kind:"project_update"`). Keep pending until meaning/scope confirmed and all agreed scoped writes succeed, then mark `confirmed`. Memory updates are NOT part of confirming it (still confirm if memory is off/fails).
- **Daily history:** `daily --date DATE --show` -> `daily --date DATE --amend --expect HASH --input-stdin`. Never alter snapshots, mark gm/gn, or run `state --rebuild` after routine edits.
- **Legacy v1 (`document_version == 1`):** never reinitialize. Inspect with read-only `task --migrate`; require explicit backed-up consent before `task --migrate --confirm` (reviewed JSON uses `status:"cancelled"` for cancelled items).
