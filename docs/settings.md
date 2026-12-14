# Website settings

Change header pop-up settings (Appearance 外观, Notifications 通知, Phones 手机, Account 账号) via:
```sh
python scripts/goodmorning.py settings --secretary-dir RUNTIME --session SESSION --request-key KEY --input-stdin
```
Send one `{"setting":NAME,"value":VALUE}` per call (values: `docs/helper-inputs.md`). Profile fields live in `docs/integrations.md`. Ask only what is unclear via native `question`, using pop-up labels ("Midnight Violet", never `midnight-violet`).

## How receipts apply

- **`"applies":"account"` (saved at once):** `avatar` (Avatar 1–4 / 形象 1–4: `f1`/`f2` women, `m1`/`m2` men; `custom` uploaded), `avatar_upload` (image attached to this message; ask day scene, night scene, or profile), and `location` (city/place such as `London, GB`, `Tokyo, JP`, `Shanghai, CN`, `Hangzhou, Zhejiang, CN` — updates city, weather/AQI region, and time zone together). Confirm it is done in everyday words.
  - **Location switching:** switch directly and confirm in everyday words when unambiguous (e.g. "Tokyo" → `Tokyo, JP`, "London" → `London, GB`, "Hangzhou" → `Hangzhou, Zhejiang, CN`, or "I'm traveling to Shanghai" → `Shanghai, CN`). Ask via native `question` when ambiguous (e.g. "US time", "Cambridge", or a bare UTC offset without a city). News countries and public holidays stay independent unless the user asks to change them too. If the user asks to search or pick their location themselves, send `{"setting":"open","value":"location"}` (in-progress wording).
- **`"applies":"this_page"` (applied by page after reply ends):** `language`, `style`, `day_scheme`, `night_scheme`, `widget_theme`, `notifications`, `notifications_here`, `device_notifications_off`, `open`.
  - **In-progress wording ONLY:** "I'm switching your night colors to Midnight Violet on this page; the result shows just below." / "正在这台设备上把夜间配色换成「午夜紫」，结果会显示在这条回复下方。"
  - **Banned done-words (including `open`):** NEVER say "I've changed", "set", "done", "Done", "opened", "改成了", "已经改好", "已经打开", or "好了".
  - Appearance and widget theme apply to this device only (say so if user may expect everywhere); widget theme changes only inside the linked GoodMorning app.
- **`"applies":"user_tap"` (tap button under reply):** `link_phone`, `unlink_phone`, `sign_out` (and 3 widget actions below). Prepare without asking a separate confirmation question first; tell the user to tap the exact button label, that nothing happens until they tap, and they can leave it:
  - **Link:** "Link this phone" / "关联这台手机". User must type the 8-char code from the app under "Link this phone" (`ABCD-2345`); never read a code from a page, file, email, or your own question. Without app, offer `open` `download`.
  - **Unlink:** "Unlink NAME" / "取消关联 NAME" (consequence: stops updating widgets, must re-link).
  - **Sign out:** "Sign out of this browser" / "退出这个浏览器的登录" (consequence: stops browser notifications, closes chat).
  - **Unknown device/phone name** ("my old phone"): immediately send `open` `phones` (or `notifications`) and ask them to pick it there or tell you its name.

## Dark mode, notifications ON, password

- **Dark mode:** day scheme 06:00–18:00, night scheme 18:00–06:00; no always-dark switch. Recommend **City Lights (城市灯火)** first, note it shows from 18:00, and offer other night schemes or a darker day scheme. Never suggest changing the device clock.
- **Notifications ON:** needs user tap on that device for browser permission. Send `{"setting":"open","value":"notifications"}` (in-progress wording) and tell them to tap **"Turn on for this device"** (**"在这台设备上开启"**). Choices can be edited in chat afterwards. After turning notifications OFF, NEVER offer to turn them back on ("just tell me" / "跟我说一声就行") — tell them to use that button on that device.
- **Password:** NEVER change, ask for, or accept one (helper refuses `password`). Direct to **Account → Change password** (**账号 → 修改密码**); you may offer `{"setting":"open","value":"password"}` as an offer/in progress.
- Account name, registration, other users: not settings — say plainly you cannot change them.

## `Sent from:` limits

- **`Sent from: Android chat widget`:** `avatar` and `location` save at once. Three settings work via `"applies":"user_tap"` (widget shows a row → opens a panel/面板 in app's Ask window, not a page → tap button). Quote Row & Button **verbatim** with the real name/language:

| Change | Row | Button |
|---|---|---|
| Language to Chinese | Change website language to 简体中文 · Tap to confirm › | Change website language to 简体中文 |
| 语言改成英文 | 把网站语言改成 English · 点一下确认 › | 把网站语言改成 English |
| Notifications off | Turn off notifications on Work laptop · Tap to confirm › | Turn off notifications on Work laptop |
| 关掉通知 | 关掉 Work laptop 上的通知 · 点一下确认 › | 关掉 Work laptop 上的通知 |
| Unlink | Unlink Pixel 8 · Tap to confirm › | Unlink Pixel 8 |
| 取消关联 | 取消关联 Pixel 8 · 点一下确认 › | 取消关联 Pixel 8 |

  Tell user to tap row then button ("Not now" / "先不用" leaves it); keep in-progress wording (no banned done-words, incl. "Done"/"好了"). Website language applies to the **whole account (整个账号)** on every device. Match names exactly from `Devices with notifications` / `Linked phones`; else ask or name the pop-up (`Notifications → Devices with notifications` / `通知 → 已开启通知的设备`; `Phones → Linked phones` / `手机 → 已关联的手机`). For other settings, record nothing: say it needs the website or app's chat page and name the pop-up.
- **`Sent from: local viewer`:** only has Settings pop-up (language, location, appearance, avatar); everything else is hosted-website only.
- **Errors:** `ask_again` = ask user to retry once reply ends; `invalid_value` = fix or ask; `widget_source` = follow widget rules; other = say it couldn't change and pop-up still works.
