# Weather usage

```bash
python scripts/goodmorning.py weather
python scripts/goodmorning.py weather --city 'London, GB'
python scripts/goodmorning.py weather --city 'Shanghai, CN'
python scripts/goodmorning.py weather --lat 51.5 --lon -0.12 --city London
python scripts/goodmorning.py weather --region global --city 'Shanghai, CN'
python scripts/goodmorning.py weather --refresh
python scripts/goodmorning.py weather --aqi-source open-meteo --json
python scripts/goodmorning.py weather --no-cache
```

For `/gm`, run once and use the default brief. Preserve warnings, `STALE`,
timestamps, and source labels in the daily weather summary. Use JSON only for
setup verification, code, or troubleshooting; do not read raw provider/cache data.
Later runs cannot reconstruct an earlier morning's forecast.
Those diagnostics are internal records, not a script for the user-facing reply.
Normal messages give weather, practical advice and AQI health level; short source
labels are enough. Do not announce successful retrieval or append a routine
model-versus-station disclaimer. Stale/unavailable data or health warnings remain
visible when they affect the user's decision, once and in concise language.

## Location and sources

- City precedence: `--city`, `GM_CITY`, `CITY`, then `secretary/profile.md`.
  Use `--profile PATH` for another profile. Explicit `--lat` and `--lon` override
  location settings; an explicit city can supply their display label.
- Confirm a country/admin-qualified city or verified coordinates. The first
  geocoder match does not prove an ambiguous name is correct. JSON includes the
  resolved country/admin and coordinates.
- Region routing: `--region mainland-china` enables mainland China provider
  routing (CMA weather + station-first AQI); `--region global` explicitly opts
  out of mainland China routing even for CN cities or coordinates. When
  `--region` is omitted, `profile.md`'s `region: mainland-china` applies only
  when using the profile's location (while `region: global` in `profile.md`
  does not opt out CN cities or coordinates—use explicit CLI `--region global`
  to opt out), and mainland China is also detected automatically from geocoded
  country (`CN`) or Open-Meteo timezone (`Asia/Shanghai`, `Asia/Urumqi`).
- Comma-qualified names search the city component and filter returned country
  ISO code/full English name and optional administrative region. Several matching
  coordinates or a country mismatch fail clearly; no arbitrary first result.
  Older first-result geocoding cache entries are not reused.
- Non-ASCII names are searched in their matching language first (for example
  `zh` for `上海`) with an English fallback. A bare native name that matches
  several places still needs a qualifier: `Shanghai, CN` or `上海, 上海市, CN`.
  Unknown non-ASCII names suggest Pinyin/English plus `--lat`/`--lon`.
- Open-Meteo weather and CAMS model AQI need no key globally. The free
  Open-Meteo service is non-commercial only and has no uptime guarantee.
- Mainland China weather enrichment and fallback: the nearest official China
  Meteorological Administration (`weather.cma.cn`) station within 80 km
  (keyless) enriches current temperature, humidity, station metadata, and active
  severe-weather alerts (`Alert:` lines). When Open-Meteo's hourly forecast is
  present, its hours ahead remain the single source for precipitation, umbrella
  advice, and the chart (`provider: "cma+open-meteo"`). If Open-Meteo fails on
  a mainland China read where CMA succeeded, CMA stands in as a standalone
  fallback (`provider: "cma"`, daily range without an hourly `frame`, and a
  `weather: ...` warning; `--day` builds a daily-range `outlook` from CMA's
  daily forecast).
- Air quality source selection: `--aqi-source auto|open-meteo|waqi|goodair|off`.
  Optional WAQI station lookups use `WAQI_TOKEN` or `WAQI_API_TOKEN` from the
  environment (never in a profile or source file; register at
  <https://aqicn.org/data-platform/token/>). Good Air (`goodairapp.com`) is
  keyless and reports live CNEMC ground-station readings within 80 km in both
  US AQI and China AQI (`china_aqi`).
- In `auto` outside mainland China, usable Open-Meteo/CAMS model AQI stays
  primary with WAQI as an optional cross-check or fallback after model failure.
  In `auto` for mainland China, live ground-station AQI is preferred in order
  `waqi-station` > `goodair-station` > `open-meteo/cams-model` fallback (CAMS is
  fetched only if every station source fails, and is omitted on `--day` reads
  for both named China cities and China coordinates). Conflicting readings are
  not averaged. Both use US AQI, but observation times and methods differ. Model
  AQI is not a local sensor.
- Model `pm25`/`o3` are concentrations (`ug/m3`); WAQI pollutant values are AQI
  subindexes, not concentrations. Preserve CMA, Good Air/CNEMC, WAQI, and
  Open-Meteo/CAMS source attribution. Check WAQI terms before publishing station
  data; do not redistribute caches/archives.

## Freshness and failures

- Cache: `.cache/goodmorning/weather/`, `$GM_CACHE_DIR/weather/`, or
  `--cache-dir DIR` plus `/weather/`.
- Geocoding and the CMA station directory are fresh for 30 days; outage fallback
  lasts up to 365 days with a warning. A changed city uses a separate key.
  Open-Meteo weather and CMA station weather are fresh for 30 minutes;
  Open-Meteo/CAMS model AQI and Good Air station AQI for 60 minutes.
- Failed refreshes may use same-local-day Open-Meteo weather/model, CMA weather,
  or Good Air data up to six hours old. Yesterday's forecast is never reused as
  today's. WAQI is live-only (never cached); station readings from WAQI and Good
  Air need an offset-bearing timestamp within the six-hour freshness window.
- `--refresh` bypasses fresh hits but retains bounded outage fallback.
  `--no-cache` disables disk reads/writes, including geocoding and CMA station
  directory fallback.
- Weather unavailable without fallback (including CMA standalone fallback for
  mainland China) exits 1 with a short error (`--json` returns an error object).
  Invalid arguments exit 2. Optional AQI or CMA enrichment failures exit 0 with
  visible warnings or fallback. AQI `off` does not mean good AQI.
- Network timeout defaults to eight seconds per socket attempt, not a whole-run
  deadline. Network errors and selected server errors get one retry.
- Initialization uses `python scripts/goodmorning.py setup --verify weather --budget 20` after consent
  to enforce an elapsed deadline including DNS and retries. Partial weather/AQI
  results remain pending verification even when weather.py exits zero.

With the provider's hourly forecast, rain, the umbrella advice and the brief's
high/low cover only the hours ahead in an 18-hour frame: 06:00–24:00, or 18:00
to noon the next day for runs after 18:00 local. An hour with at least 50%
precipitation probability is wet; a snow day is not rain. Advice names a later
start ("umbrella for after 21:00"). When the current hour is dry, a current
drizzle, rain, shower or snow condition is dropped (`condition` null), so the
brief never pairs "light drizzle" with "dry until 09:00". When it is wet, the
brief names the condition in the rain clause ("rain likely now, light drizzle"),
never beside the temperature. JSON adds `ahead` and `frame` (hourly temperature, rain chance and AQI,
sunrise/sunset, night spans, source links). When AQI comes from a live ground
station (`waqi-station` or `goodair-station`), hourly air slots in `frame.hours`
stay `null` (no fabricated hourly curve) and `frame.air_now` holds
`{"us": <int>}` (plus `"cn": <int>` when China AQI is reported).
`frame.as_of` holds the Open-Meteo forecast and AQI times, each
`[HH:MM, stale]`, with AQI null when no reading was usable. When CMA enriched
the read, `station` carries CMA's station metadata with `observed_at` converted
from `Asia/Shanghai` into the location's local timezone (for example
`Asia/Urumqi`) and CMA's own `cache_state`, leaving `time` and
`frame.as_of.forecast` truthful to Open-Meteo. Browser jobs keep the whole morning read and, when the
section is published, fill each card's value from it and attach `frame`, so the
cards' figures, charts, sources and times are code-owned; the model writes only
each card's advice and the note.

`--day YYYY-MM-DD` (the evening's Weather tomorrow) reads that day's 06:00–24:00
instead, with the same wet-hour rule and that day's own snow flag, and no live
station air quality (mainland China in `auto` mode omits CAMS model AQI too). JSON adds `outlook`, the card the page shows:
`["outlook",low,high,icon,sky,compare,alert,bring]`. `sky` is the rain or snow
shape (dry, all day, until, from, between, on and off) with whole-hour times;
`compare` is warmer or cooler than today's 06:00–24:00 high, only from a 3°C
difference ("much" from 6°C); `alert` is at most one heads-up (storm with wet
hours, snow, freezing, a 30°C high); `bring` is clothing by the rounded high,
layers for an 8°C swing, then an umbrella (after a time when rain starts later)
and waterproof shoes, or boots for snow. The chart and the shapes need all 18
provider-local hours from 06:00 to 23:00; with any missing (or on CMA standalone
fallback), the card keeps that
day's daily low and high, `sky` is only "rain/snow likely" (from the daily
maximum chance, or the day's code when that is missing) or dry, the comparison
uses today's daily high, and JSON has no `frame`. A missing AQI hour keeps the
weather frame without air. Without that day's daily range either, it exits 1.

Without hourly data, `rain yes` is a full-local-day umbrella heuristic: at least 50% precipitation
probability without a snow forecast, or a rain/storm code or more than 0.2 mm
rain/showers when the probability is at least 30% or missing. A rain code with a
lower probability is `no`, so the brief never pairs an umbrella with 0%. Missing
facts can produce `unknown`; snow does not automatically mean rain. This brief is not a severe-weather alert service.

JSON includes location, local date/time/timezone, daily conditions, `station`
and `alarms` (when CMA is used), freshness,
and warnings. `cache_state` is `live`, `cached`, or `stale`; `fetched_at` is fetch
time, not model issuance time. Station AQI times retain their UTC offsets.
