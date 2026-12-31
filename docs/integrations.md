# Profile, integrations, releases and avatars

Profile lines in `RUNTIME/profile.md` use `key: "value"` (`""` clears). Edit ONLY confirmed field line(s), keep unrelated lines, read edited line back. Confirm in everyday words — never expose profile field names, IDs, or symbol prefixes. No state rebuild or provider checks unless authorized.

## Core profile & preferences

- **Names (`secretary_name`, `user_name`):** 1–30 chars, >=1 letter/number, no control chars; ask only if spelling is unclear; `""` `user_name` greets unnamed; apply immediately.
- **Location ("I moved", "I'm traveling to…", "Switch my time zone to…"):** use `settings` (`{"setting":"location","value":"City, Province/State, CC"}` in `docs/settings.md`), which updates `city`, `region` (`"mainland-china"` or `"global"`), and `timezone` together immediately. `news_country` and `holiday_countries` stay independent unless the user asks to change them too. Verify weather only if authorized.
- **News:** categories are fixed (AI, world, national, and local Life news based on the user's configured location, omitted on quiet days), none can be turned off. If asked to favor/drop a topic, say briefings cannot follow topic preferences, offer country/outlet/location settings, save nothing. Bundled national feeds: `US`, `GB`, `CA`, `AU`, `CN` (`news_country` primary, `news_additional_countries` comma-separated). Custom country feeds need an owner/admin-supplied full feed config (`--sources PATH`, NOT a merge overlay) set via `news_sources_path`.
- **Birthday (`birthday`):** `"MM-DD"` only (never year/age; `""` clears). User's own birthday lives here, never in calendar. Morning briefing opens with a birthday card (also on About me).
- **Gender (`gender`):** `woman`, `man`, `unspecified` — only picks About me icon in page bar. Save only as stated; never infer or use elsewhere.
- **Celebrations** (birthday, festive holidays, anniversaries, milestones) are always on; if asked to turn off, say they cannot be turned off, offer to clear birthday, save nothing else.
- **Weekly letter (`weekly_letter`):** on unless `"false"`; toggling keeps saved letters. Sunday's evening briefing writes a week letter (finished work, habits, saved ideas, next week's plans) on Letters ("来信") with a short notice at end of briefing. Promise no other notifications.
- Confirm edits to `occupations`, `expertise_fields`, `special_needs`, `work_days`, `work_hours`, `sleep_time`, `secretary_tone` before writing.
- **Provider checks (`setup --verify`):** run `setup --secretary-dir RUNTIME --verify SELECTED_CHECKS --budget 20` (`weather`, `news`) only when explicitly authorized. Inspect returned statuses, counts, and warnings (not exit codes alone); if checks were not authorized, report plainly that none were performed rather than inferring integration status.
- **Ad hoc weather & news reads:** `weather --secretary-dir RUNTIME --city "CITY"` and `news --latest --country CC --timezone ZONE --format json --view sections` are stateless reads that save nothing. Format temperatures as e.g. `16°C (14.5–20.4°C)` and never treat missing/unknown AQI as good air.

## Anime (`anime`)

A profile/list URL (e.g. `myanimelist.net/animelist/NAME`) answers both source and account: pass unchanged to `--check-account` (returns both; don't re-ask).
1. Source (if empty/changing): **AniList** (English titles, exact times), **Bangumi** (Chinese titles/episode names, dates only), or **MyAnimeList** (their MAL list; titles/times from AniList).
2. Watching list and/or individual shows (either alone works). Note briefly where username is (`anilist.co/user/NAME`, `bgm.tv/user/NAME`, `myanimelist.net/profile/NAME`; link works) and list must be public; reread every night briefing.
3. `anime --secretary-dir RUNTIME --source SOURCE --check-account NAME`: on `not_found`, ask to check spelling/privacy, save nothing until verified; save returned `source` & `account`. On `mal_unconfigured`, say MAL is unavailable and offer AniList/Bangumi.
4. `anime --secretary-dir RUNTIME --source SOURCE --search "TITLE" --website-language CODE`: use ID only on one clear show+season match; else native `question`. No season named = main TV series (films/specials/tie-ins aren't ambiguous; multiple seasons are).
5. Save `anime_updates: "true"`, `anime_source`, `anime_account`, `anime_titles` (comma-separated IDs). Switching source requires re-searching shows. Off = `anime_updates: "false"` (keep other lines).
6. Confirm (website language title only): next night briefing shows **"New episodes"** (**"追番更新"**) with covers and episodes since prior night briefing (or short line if none); followed list auto-updates. No notifications or watch links.

## Steam games (`games`)

Ask only missing items via native `question`:
1. `game_country`: 2-letter Steam store region (offer city's country first).
2. `game_threshold`: whole % off (1–100; e.g. `50` = >=50% off). Chinese 折 is share paid: 七折 = `30`, 五折 = `50`, 两折 = `80`.
3. Wishlist and/or games (either alone works). Ask for Steam profile link (Steam top name → Profile → copy URL). Verify: `games --secretary-dir RUNTIME --check-account NAME`. On `not_found`, say display/login names don't work and ask for link. If `wishlist` is `0`, say empty or private; to share: **Profile > Edit Profile > Privacy Settings**, set **"My profile"** and **"Game details"** to Public (Chinese: **编辑个人资料 > 隐私设置**, **「我的个人资料」** 和 **「游戏详情」** 设为公开 — also exposes owned games, playtime, current game); ask whether to keep following. Save returned `account`, never display name.
4. `games --secretary-dir RUNTIME --search "TITLE" --country CC --website-language CODE`: one clear match only (DLC/soundtracks/kits aren't ambiguous; separate editions/remakes are — ask).
5. `game_titles`: `APPID:PERCENT` only when that game's threshold differs from `game_threshold` (wishlisted or not); else bare `APPID`.
6. Save `game_sales: "true"`, `game_country`, `game_account`, `game_threshold`, `game_titles`. Off = `game_sales: "false"` (keep other lines).
7. Confirm: next night briefing shows **"Game sales"** (**"游戏特惠"**) with price and sale end every night while on sale (or short line if none). No alerts, predictions, or store links.

## Stocks (`stocks`)

Only **A-shares** (Shanghai/Shenzhen/Beijing) and **US-listed stocks/ETFs**; plainly omit anything else (HK, off-exchange funds, crypto).
1. Read name/code, shares, optional cost/share (成本价/持仓成本/Avg cost) from text/screenshot. Never read market value, P/L, %, or today's change as shares/cost. Ask if blurry/cut off/missing. Mention once that cost adds total gain/loss without insisting.
2. `stocks --search "NAME OR CODE"`; ask via native `question` if ambiguous.
3. Build `SYMBOL:SHARES[:COST]` (`sh600519:100:1650.5`, `usAAPL:12.5`) for full resulting list; **preserve `@DATE` verbatim** on unchanged saved entries; new/changed omit it. Run `stocks --secretary-dir RUNTIME --check "ENTRIES" --website-language CODE`. Fix `not_found` with user.
4. **Mandatory full-list confirmation:** EVERY change (first save, buy, sell, fix, replace — even exact numbers) MUST display the full resulting list (name, returned `code`, shares, cost) and wait for explicit confirmation. Ask add-vs-replace if unclear.
5. Save `stock_report: "true"` and `stock_holdings` = returned `save` string verbatim (never write `@DATE` yourself). Selling all removes entry. Off = `stock_report: "false"` (keep holdings).
6. Confirm: next night briefing shows **"Stocks"** (**"持仓盈亏"**) for latest closed trading day (A-shares today; US latest finished session), ¥ and $ totals separate, total gain/loss if cost set. No auto-updates (tell secretary on buys/sells). Future cash dividends add pre-tax; bonus/transfer shares (送股, 转增) bring a night-briefing note asking to restate shares. No alerts, forecasts, or advice.

## Public holidays (`holidays`)

Run `holidays --list --website-language CODE`, ask via native `question` (offer city's country & news countries first). Follows ONLY this answer. Multiple ok. **UK, AU, CA** need nation/state/province — ask if only country named. Run `holidays --check "CODES"`, save `save` value verbatim (`"none"` if none/skipped). Confirm: Schedule/briefings show those holidays, and for China make-up workdays (**调休上班**) for government-announced years. Also on About me → Public holidays.

## What's new (`releases`)

Run `releases --secretary-dir RUNTIME --website-language CODE` once with one scope: none (last 7d; `fallback` = older latest release, say so), `--version 0.75`/`0.75.0`, `--after V`/`--from V` (opt `--to V`), `--last N` (1–20), `--since DATE` (from `Prepared context.date`), or `--search "WORDS"` (1–3 words).
- Only source: never read release files or invent plans/reasons/future releases.
- Reply: (1) span in everyday words (versions only if user named one); (2) <=5 highlights from `added`/`changed`; (3) one line summing `fixed`/`removed`/`security` + every `notes` item; (4) if `older_not_shown`, note older changes omitted and point to **What's new** (**最近更新**) at top of page. Note Android app update items.
- `--search`: answer ONLY with matches (what changed & when); if none, say release notes don't mention it and offer latest changes. `version_not_found` -> say so + `latest`. Never mention releases unasked.

## Avatar inspection (`avatar-preview`)

Only when asked to create/compare avatars: `avatar-preview --secretary-dir RUNTIME --source PATH` (<=4 sources/call), read returned private WebP. Draft only in `RUNTIME`; publish full-quality original via `settings` `avatar_upload` (`docs/settings.md`), never preview. **Never** use previews for OCR, science figures, or documents.
