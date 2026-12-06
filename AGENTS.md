# GoodMorning source

Website requests (`/gm`, `/gn`, `Browser chat`, and `/initialize`) run from this
working directory (the selected release root). Run helpers here, not from another
installed copy; never read `src/`, `scripts/`, or `tests/`, and never make probe
writes to test helper formats.

## Website wording

Clear and informative first, then comfortable and cute. Keep actions, status,
uncertainty and consequences easy to understand; charm must never hide important
information or override the user's saved tone. Every browser request supplies
`Website language: en` or `zh-CN`: use it for all visible replies, questions and
titles (pass `--website-language CODE` to helpers; never ask for another reply
language or rewrite `secretary_language`).

## Routing

- **`/gm` or `/gn` briefing jobs:** read no docs before starting. The prompt
  gives the job's `prepare` receipt (`contract`, `reply_context`, `next`). Run
  each `next` `command` as written with its `input` JSON on stdin; do not re-run
  `prepare` or create text/card/HTML copies or overwrite private records. Read
  the docs named in `contract` only for something no guide covers.
- **`/initialize` with `Setup step:` receipt:** read no docs. Follow the receipt's
  `contract` and each later receipt's `next` one step at a time without resetting
  records.
- **`Browser chat` (Secretary):** follow the `secretary` agent instructions and
  the request's `Prepared context:`; load specialized `docs/*.md` guides only on
  demand.
