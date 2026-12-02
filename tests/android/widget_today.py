"""Emulator check for the Today widget's checklist (#371), against a local fake server.

    python tests/android/widget_today.py --serial emulator-5554

Needs what widget_chat.py needs, and reuses its fake server, Device and setup. The widget is placed at its
default 2×2 size and checked through a tick, the Undo, an offline queue sent in order once the server is
back, a refused tap, a queued tap that outlives the app's process, two taps racing a sync, a tap outside
the row, and the 04:00 rollover to the cached next day. The day is the
account's (UTC here) from 04:00, worked out from the real clock as the server would. Logs and screenshots
go to `--out` (default: the project scratch folder).
"""

import argparse
import json
import os
import sys
import threading
import time
from datetime import UTC, datetime, timedelta
from http.server import ThreadingHTTPServer
from pathlib import Path
from urllib.parse import parse_qs, urlsplit
from xml.etree import ElementTree

sys.path.insert(0, str(Path(__file__).resolve().parent))
from widget_chat import LINK_PROMPT, PACKAGE, Device, Fake, build, fresh_app, preflight

REFUSAL = "This task changed since the page loaded."
# The app's own words for a 409; the small widget shows them beside the row, without its title.
CHANGED = {
    "en": "Changed elsewhere, so it’s back as it was.",
    "zh-CN": "这条在别处改过了，已恢复原样。",
}


class Schedule(Fake):
    """The summary with a schedule, and the tick endpoint: answering, down (503) or refusing (409)."""

    def __init__(self):
        super().__init__()
        self.mode = "ok"
        self.rolled = False
        self.many_tasks = False
        self.language = "en"
        self.widgets = "day"
        self.ticks = []
        self.revisions = {
            "cu_b": 5,
            "task_a": 2,
            "cu_c": 1,
            "task_d": 1,
            "task_e": 1,
            "task_f": 1,
        }
        self.done = {}

    def day(self, offset):
        return (
            (datetime.now(UTC) - timedelta(hours=4) + timedelta(days=offset))
            .date()
            .isoformat()
        )

    def tasks(self, date):
        def row(id, text, kind, **extra):
            return {
                "id": id,
                "text": text,
                "kind": kind,
                "done": self.done.get((id, date), False),
                "revision": self.revisions[id],
                "tickable": True,
                "status": "open",
                "project": "",
                "optional": False,
                **extra,
            }

        items = [
            # Times of day (#395) lead each row's second line; their order matches the routines-first one.
            row(
                "task_a",
                "Pick up a parcel",
                "todo",
                project="Home",
                time_of_day="evening",
            ),
            row("cu_b", "Stretch", "routine", cadence="Every day", time_of_day="08:00"),
            {
                "text": "Report due",
                "kind": "deadline",
                "done": False,
                "tickable": False,
            },
        ]
        if self.many_tasks:
            items.extend(
                [
                    row(
                        "cu_c",
                        "Take vitamins",
                        "routine",
                        cadence="Every day",
                        time_of_day="08:30",
                    ),
                    row(
                        "task_d",
                        "Water the plants",
                        "todo",
                        project="Home",
                        time_of_day="morning",
                    ),
                    row(
                        "task_e",
                        "Review design slides",
                        "todo",
                        project="Work",
                        time_of_day="14:00",
                    ),
                    row(
                        "task_f",
                        "Call the bank",
                        "todo",
                        project="Admin",
                        time_of_day="16:30",
                    ),
                ]
            )
        return items

    def events(self, offset):
        if not self.many_tasks:
            return []
        if offset == 0:
            return [
                {
                    "time": "09:00",
                    "end": "09:45",
                    "subject": "Team standup",
                    "location": "Room 4",
                },
                {
                    "time": "11:00",
                    "end": "12:00",
                    "subject": "Architecture review",
                    "location": "Studio B",
                },
                {
                    "time": "12:30",
                    "end": "13:30",
                    "subject": "Lunch with Sam",
                    "location": "Café Lumen",
                },
                {
                    "time": "15:00",
                    "end": "15:45",
                    "subject": "Dentist checkup",
                    "location": "High Street",
                },
                {
                    "time": "18:30",
                    "end": "20:00",
                    "subject": "Dinner with Mia",
                    "location": "Soho",
                },
            ]
        if offset % 2 == 1:
            return [
                {"time": "10:00", "subject": f"Day {offset + 1} planning"},
                {"time": "15:30", "subject": f"Day {offset + 1} sync"},
            ]
        return [{"time": "11:00", "subject": f"Day {offset + 1} catch-up"}]

    def sample_briefings(self):
        if not self.many_tasks:
            return None
        stories = [
            {
                "style": "story",
                "title": f"Story {i}: City expands riverside parks and cycling routes",
                "text": "New green corridors connect four neighborhoods along the river with shaded paths.",
                "source": "City Gazette",
            }
            for i in range(1, 7)
        ]
        sections = [
            {
                "type": "weather",
                "title": "Weather",
                "note": "Clear skies and mild breeze",
                "rows": [
                    {
                        "style": "text",
                        "text": "High 21°, low 12° with dry air through the evening.",
                    }
                ],
            },
            {
                "type": "schedule",
                "title": "Schedule",
                "note": "Five appointments today",
                "rows": [
                    {
                        "style": "item",
                        "side": "09:00",
                        "title": "Team standup",
                        "text": "Room 4",
                    }
                ],
            },
            {
                "type": "todos",
                "title": "Priorities",
                "note": "Six checklist items",
                "rows": [
                    {
                        "style": "text",
                        "text": "Finish design slides before the afternoon review.",
                    }
                ],
            },
            {
                "type": "news",
                "title": "Top stories",
                "note": "Morning roundup",
                "rows": stories[:4],
            },
            {
                "type": "news",
                "title": "Science & tech",
                "note": "Worth reading",
                "rows": stories[4:],
            },
        ]
        return {
            "date": self.day(0),
            "editions": {
                "gm": {
                    "state": "ready",
                    "greeting": "Good morning!",
                    "opening": "Clear skies and a full Thursday ahead.",
                    "sections": sections,
                    "closing": "Have a calm, focused day.",
                },
                "gn": {
                    "state": "ready",
                    "greeting": "Good evening!",
                    "opening": "Here is how today wrapped up and what comes tomorrow.",
                    "sections": sections,
                    "closing": "Rest well tonight.",
                },
            },
        }

    def summary(self):
        data = super().summary()
        data["language"] = self.language
        data["appearance"]["widgets"] = self.widgets
        # Rolled: fetched before 04:00, so its first day is now yesterday and today is the cached next day.
        if self.many_tasks:
            dates = [self.day(offset) for offset in range(7)]
        else:
            dates = (
                [self.day(-1), self.day(0)]
                if self.rolled
                else [self.day(0), self.day(1)]
            )
        data["schedule"] = {
            "today": dates[0],
            "timezone": "UTC",
            "days": [
                {
                    "date": date,
                    "events": self.events(offset),
                    "tasks": self.tasks(date),
                }
                for offset, date in enumerate(dates)
            ],
            "warnings": [],
        }
        data["briefings"] = self.sample_briefings()
        return data

    def handler(fake):
        base = Fake.handler(fake)

        class Handler(base):
            def answer(self):
                if urlsplit(self.path).path != "/api/app/schedule/tick":
                    return super().answer()
                body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
                with fake.lock:
                    fake.requests.append((time.time(), self.command, self.path))
                    fake.ticks.append((fake.mode, body))
                if fake.mode == "down":
                    self.send_response(503)
                    self.send_header("Content-Length", "0")
                    self.end_headers()
                    return
                if fake.mode == "refuse":
                    raw = json.dumps({"error": REFUSAL}).encode()
                    self.send_response(409)
                    self.send_header("Content-Type", "application/json")
                    self.send_header("Content-Length", str(len(raw)))
                    self.end_headers()
                    self.wfile.write(raw)
                    return
                with fake.lock:
                    fake.revisions[body["id"]] += 1
                    fake.done[(body["id"], body["date"])] = body["done"]
                    revision = fake.revisions[body["id"]]
                self.reply(
                    {
                        "saved": True,
                        "id": body["id"],
                        "date": body["date"],
                        "done": body["done"],
                        "revision": revision,
                    }
                )

            do_GET = do_POST = answer

        return Handler


def widget_bounds(device, label_prefix="TODAY"):
    """The widget's left, top, right and bottom on screen: its largest view around a label."""
    device.shell("uiautomator dump /sdcard/gm-ui.xml >/dev/null", check=False)
    raw = device.run("exec-out", "cat", "/sdcard/gm-ui.xml", check=False)
    try:
        tree = ElementTree.fromstring(raw[raw.index("<?xml") :])
    except (ElementTree.ParseError, ValueError):
        return None
    found = None
    for node in tree.iter("node"):
        if node.get("package") != PACKAGE or not any(
            inner.get("text", "").startswith(label_prefix)
            for inner in node.iter("node")
        ):
            continue
        box = [
            int(n)
            for n in node.get("bounds", "").replace("][", ",").strip("[]").split(",")
        ]
        if found is None or (box[2] - box[0]) * (box[3] - box[1]) > (
            found[2] - found[0]
        ) * (found[3] - found[1]):
            found = box
    return found


def swipe_widget(device, box, dy_ratio=-0.45, duration=450):
    """Scrolls inside a widget's list area (negative dy_ratio scrolls down to later items)."""
    left, top, right, bottom = box
    x = (left + right) // 2
    list_top = top + int((bottom - top) * 0.42)
    list_bottom = bottom - 24
    y1 = list_bottom if dy_ratio < 0 else list_top
    y2 = max(list_top, min(list_bottom, int(y1 + (bottom - top) * dy_ratio)))
    device.shell(f"input swipe {x} {y1} {x} {y2} {duration}")
    time.sleep(1.0)


def resize(device, wider, taller):
    """Resizes the widget with the launcher's handles: a long press, then the right and bottom handles."""
    box = widget_bounds(device)
    if not box:
        return None
    left, top, right, bottom = box
    middle, center = (left + right) // 2, (top + bottom) // 2
    device.shell(f"input swipe {middle} {center} {middle} {center} 1500")
    time.sleep(2)
    if wider:
        device.shell(f"input swipe {right} {center} {right + wider} {center} 1200")
        time.sleep(1)
    if taller:
        device.shell(f"input swipe {middle} {bottom} {middle} {bottom + taller} 1200")
        time.sleep(1)
    device.shell("input keyevent KEYCODE_HOME")
    time.sleep(3)
    return widget_bounds(device)


def main():
    parser = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter
    )
    parser.add_argument("--serial", default=os.environ.get("ANDROID_SERIAL"))
    parser.add_argument(
        "--out",
        type=Path,
        default=Path.home() / "t3-apps/GoodMorning/scratch/android-widget-today",
    )
    parser.add_argument(
        "--skip-build", action="store_true", help="install the debug APK already built"
    )
    arguments = parser.parse_args()
    adb, problem = preflight(arguments)
    if problem:
        print("PREFLIGHT FAIL: " + problem)
        return 2
    out = arguments.out
    out.mkdir(parents=True, exist_ok=True)
    (out / "adb.log").write_bytes(b"")
    results = []

    def check(name, passed, detail=""):
        results.append(passed)
        print(
            f"{'PASS' if passed else 'FAIL'} {name}"
            + (f": {detail}" if detail else ""),
            flush=True,
        )

    apk = build(arguments, out)
    if apk is None:
        return 1
    fake = Schedule()
    server = ThreadingHTTPServer(("127.0.0.1", 0), fake.handler())
    threading.Thread(target=server.serve_forever, daemon=True).start()
    origin = f"http://10.0.2.2:{server.server_address[1]}"
    device = Device(adb, arguments.serial, out)

    def home():
        """The home screen, at the launcher page holding the widget."""
        device.shell("input keyevent KEYCODE_HOME")
        time.sleep(2)
        for _ in range(6):
            if device.find(
                lambda text: text.startswith(("TODAY", "今天", LINK_PROMPT)), timeout=2
            ):
                return
            device.shell("input swipe 860 1200 200 1200 300")
            time.sleep(1)

    def sync():
        device.hook("--ez sync true")
        time.sleep(4)
        home()

    def shows(text, timeout=15):
        return device.find(lambda seen: seen == text, timeout=timeout)

    def seen():
        return device.texts()[:12]

    def soon_after(node, screenshot_name=None):
        """Taps the node and reads the widget quickly while its 5-second Undo still shows."""
        if node:
            device.tap(node)
        time.sleep(0.6)
        if screenshot_name:
            device.screenshot(screenshot_name)
        return {
            text: (text, package, x, y, checked)
            for text, package, x, y, checked, *_ in device.nodes()
            if text
        }

    try:
        fresh_app(device, apk, origin)
        device.pin("Checklist")
        device.hook("--ez sync true")
        time.sleep(2)
        home()
        prompt = device.find(lambda text: text.startswith(LINK_PROMPT), timeout=20)
        check(
            "widget placed and unlinked",
            prompt is not None,
            "" if prompt else f"screen: {device.screenshot('placed')}",
        )
        if not prompt:
            return 1
        moment = time.time()
        device.tap(prompt)  # Link this phone pairs with the fake server and syncs.
        deadline = time.time() + 40
        while time.time() < deadline and not fake.since(moment, "/api/app/sync"):
            time.sleep(1)
        check(
            "app links through the fake server",
            bool(fake.since(moment, "/api/app/sync")),
        )
        home()

        # Routines first; the deadline is not part of the list or its count.
        title = shows("0/2", 20)
        row = shows("Stretch")
        check(
            "small widget: count and the next routine",
            title is not None and row is not None,
            f"saw {seen()}",
        )
        device.screenshot("today-small")

        # A tick flips at once, offers Undo and keeps the row where it was, then settles on the next row.
        snapshot = soon_after(row)
        check(
            "after the tick: 1/2, the row stays with Undo",
            {"1/2", "Stretch", "Undo"} <= set(snapshot),
            f"saw {list(snapshot)[:12]}",
        )
        device.screenshot("today-small-undo")
        deadline = time.time() + 10  # The job sends it, without waiting for a sync.
        while time.time() < deadline and not fake.ticks:
            time.sleep(0.5)
        sent = [body for _, body in fake.ticks]
        check(
            "tick reaches the server with the row's revision and today's date",
            sent[-1:]
            and sent[-1]["id"] == "cu_b"
            and sent[-1]["revision"] == 5
            and sent[-1]["done"] is True
            and sent[-1]["date"] == fake.day(0),
            f"sent {sent}",
        )
        time.sleep(4)
        home()
        check(
            "once Undo ends the next row shows",
            shows("Pick up a parcel", 10) is not None and not shows("Undo", 2),
            f"saw {seen()}",
        )

        # Offline: the tap waits on the phone; Undo queues the opposite; both go out in order once back.
        fake.mode = "down"
        snapshot = soon_after(
            shows("Pick up a parcel"), screenshot_name="today-small-offline"
        )
        if "Undo" in snapshot:
            device.tap(snapshot["Undo"])
        check(
            "offline: the tick shows and waits",
            {"All done", "Pick up a parcel", "Not sent yet", "Undo"} <= set(snapshot),
            f"saw {list(snapshot)[:12]}",
        )
        time.sleep(3)
        attempts = [body for mode, body in fake.ticks if mode == "down"]
        fake.mode = "ok"
        before = len(fake.ticks)
        sync()
        time.sleep(3)
        later = [body for _, body in fake.ticks[before:]]
        check(
            "back online: waiting ticks go out one at a time, the retry with its key, the next with the new revision",
            len(later) == 2
            and attempts
            and later[0]["key"] == attempts[0]["key"]
            and later[0]["done"] is True
            and later[0]["revision"] == 2
            and later[1]["done"] is False
            and later[1]["revision"] == 3,
            f"while down {attempts}; then {later}",
        )
        check(
            "after sending: back to 1/2",
            shows("1/2", 10) is not None and not shows("Not sent yet", 2),
            f"saw {seen()}",
        )

        # A refused tap puts the row back and says so in the app's words, in each language.
        fake.mode = "refuse"
        for language in ("en", "zh-CN"):
            fake.language = language
            sync()
            parcel = shows("Pick up a parcel")
            if parcel:
                device.tap(parcel)
            time.sleep(4)
            home()
            reason = device.find(lambda text: text == CHANGED[language], timeout=10)
            check(
                f"refused ({language}): the app's message shows and the row is open again",
                reason is not None and shows("1/2", 5) is not None,
                f"saw {seen()}",
            )
            device.screenshot(f"today-small-refused-{language}")
        fake.language = "en"
        sync()

        # Queued while the server is down, then the app's process ends: the job still sends it once back.
        fake.mode = "down"
        before = len(fake.ticks)
        parcel = shows("Pick up a parcel")
        if parcel:
            device.tap(parcel)
        time.sleep(4)
        # am kill skips the process while its tap job runs; force-stop would cancel the job under test.
        killed = False
        for _ in range(15):
            device.shell(f"am kill {PACKAGE}")
            time.sleep(1)
            killed = not device.shell(f"pidof {PACKAGE}", check=False).strip()
            if killed:
                break
        fake.mode = "ok"
        deadline = time.time() + 150  # The job's backoff starts at 30 seconds.
        delivered = []
        while time.time() < deadline and not delivered:
            delivered = [
                body
                for mode, body in fake.ticks[before:]
                if mode == "ok" and body["id"] == "task_a"
            ]
            time.sleep(2)
        check(
            "process ended with a tap queued: the job sends it once the server is back",
            killed and len(delivered) == 1 and delivered[0]["done"] is True,
            f"killed {killed}; sent {[body for _, body in fake.ticks[before:]]}",
        )
        home()
        check(
            "after the job: all done and nothing waiting",
            shows("All done", 15) is not None and not shows("Not sent yet", 2),
            f"saw {seen()}",
        )

        # Two taps, a sync and a chat send at once: each tap goes out once, in order, and none is lost.
        before = len(fake.ticks)
        device.hook(f"--es race task_a,cu_b --es date {fake.day(0)}")
        deadline = time.time() + 20
        while time.time() < deadline and len(fake.ticks) - before < 2:
            time.sleep(0.5)
        time.sleep(3)
        raced = [body for _, body in fake.ticks[before:]]
        home()
        check(
            "racing a sync: both taps go out once and the widget shows them",
            sorted(body["id"] for body in raced) == ["cu_b", "task_a"]
            and all(body["done"] is False for body in raced)
            and shows("0/2", 15) is not None
            and not shows("Not sent yet", 2),
            f"sent {raced}; saw {seen()}",
        )

        # Outside the row: the day schedule in the app.
        moment = time.time()
        count = shows("0/2")
        if count:
            device.tap(count)
        deadline = time.time() + 30
        opened = []
        while time.time() < deadline and not opened:
            opened = [
                parse_qs(urlsplit(entry[2]).query).get("next", [""])[0]
                for entry in fake.since(moment, "/app")
            ]
            time.sleep(1)
        check(
            "a tap outside the row opens /schedule?view=day",
            opened[:1] == ["/schedule?view=day"],
            f"opened {opened or 'nothing'}",
        )
        home()

        # 04:00 passed since the last summary: the cached next day shows and ticks, without a new sync first.
        fake.rolled = True
        fake.done.clear()
        sync()
        fake.mode = "down"  # No answer may stand in for the rollover.
        stretch = shows("Stretch", 10)
        check(
            "rolled over: the cached next day's list",
            shows("0/2", 5) is not None and stretch is not None,
            f"saw {seen()}",
        )
        before = len(fake.ticks)
        if stretch:
            device.tap(stretch)
        time.sleep(3)
        later = [body for _, body in fake.ticks[before:]]
        check(
            "rolled over: a tick goes out for today's date",
            later[:1] and later[0]["date"] == fake.day(0),
            f"sent {later}",
        )
        fake.mode = "ok"
        sync()
        device.screenshot("today-small-rolled")

        def gallery(size):
            for language in ("en", "zh-CN"):
                for scheme in ("day", "night"):
                    fake.language, fake.widgets = language, scheme
                    sync()
                    device.screenshot(f"today-{size}-{scheme}-{language}")
            fake.language, fake.widgets = "en", "day"
            sync()

        gallery("small")
        # Large: resized to about 4×4, the whole list under the progress, done rows under "Done · N".
        before = widget_bounds(device)
        after = resize(device, 560, 700)
        home()
        label = device.find(lambda text: text.startswith("TODAY · "), timeout=15)
        check(
            "large widget: the whole list with its progress and Done · N",
            label is not None
            and shows("1 of 2 done", 5) is not None
            and shows("Pick up a parcel", 5) is not None
            and shows("Stretch", 5) is not None
            and shows("Done · 1", 5) is not None,
            f"bounds {before} -> {after}; saw {seen()}",
        )
        check(
            "large widget: each time of day leads its row's second line",
            all(
                shows(text, 5) is not None
                for text in ("08:00", "· Every day", "In the evening", "· Home")
            ),
            f"saw {seen()}",
        )
        if label:
            gallery("large")
            # The large list ticks a row too, with Undo in its header.
            snapshot = soon_after(shows("Pick up a parcel"))
            check(
                "large widget: a row ticks, with Undo",
                {"All done for today", "Undo"} <= set(snapshot),
                f"saw {list(snapshot)[:14]}",
            )
            device.screenshot("today-large-undo")
            time.sleep(5)
            home()
            check(
                "large widget: all done settles under Done · 2",
                shows("Done · 2", 10) is not None,
                f"saw {seen()}",
            )
            device.screenshot("today-large-all-done")
            resize(device, -560, -700)  # Back to 2×2 for multi-item small-size checks.

        # --- #437, #438, #440: Multi-item small scrolling (2×2 & 4×2), scroll preservation, and list overflow cues ---
        fake.rolled = False
        fake.many_tasks = True
        fake.done.clear()
        fake.language, fake.widgets = "en", "day"
        sync()

        # 2×2 Checklist with 6 items: scrollable, edge fade + persistent scrollbar, ticks & preserves scroll.
        check(
            "2×2 checklist with 6 items shows 0/6 and first item",
            shows("0/6", 10) is not None and shows("Stretch", 5) is not None,
            f"saw {seen()}",
        )
        device.screenshot("checklist-2x2-top")
        box2x2 = widget_bounds(device, "TODAY")
        if box2x2:
            for _ in range(3):
                if shows("Pick up a parcel", 1) or shows("Call the bank", 1):
                    break
                swipe_widget(device, box2x2, -0.55)
        scrolled_target = shows("Call the bank", 3) or shows("Pick up a parcel", 3)
        check(
            "2×2 checklist scrolls to lower items (#437)",
            scrolled_target is not None,
            f"box {box2x2}; saw {seen()}",
        )
        device.screenshot("checklist-2x2-scrolled")
        if scrolled_target:
            target_text = scrolled_target[0]
            snapshot = soon_after(scrolled_target)
            check(
                "2×2 scrolled tick shows 1/6, Undo footer, and preserves scroll position (#437/#440)",
                {"1/6", "Undo", target_text} <= set(snapshot),
                f"saw {list(snapshot)[:14]}",
            )
            device.screenshot("checklist-2x2-undo")
            if "Undo" in snapshot:
                device.tap(snapshot["Undo"])
                time.sleep(1.5)
                check(
                    "2×2 Undo unticks immediately back to 0/6 (#440)",
                    shows("0/6", 5) is not None,
                    f"saw {seen()}",
                )

        # 4×2 Checklist (wide but still small < 250dp tall): collapsed empty footer fits 2+ rows immediately.
        box4x2 = resize(device, 560, 0)
        home()
        sync()
        if box4x2:
            for _ in range(3):
                if shows("Water the plants", 1) and shows("Stretch", 1):
                    break
                swipe_widget(device, box4x2, 0.55)
        check(
            "4×2 checklist uses compact layout and shows 2+ rows with collapsed empty footer (#437)",
            shows("0/6", 10) is not None
            and shows("Water the plants", 5) is not None
            and shows("Stretch", 5) is not None,
            f"bounds {box4x2}; saw {seen()}",
        )
        device.screenshot("checklist-4x2-top")
        if box4x2:
            swipe_widget(device, box4x2, -0.5)
        lower4x2 = (
            shows("Call the bank", 3)
            or shows("Pick up a parcel", 3)
            or shows("Review design slides", 3)
        )
        if lower4x2:
            snapshot = soon_after(lower4x2, screenshot_name="checklist-4x2-undo")
            if "Undo" in snapshot:
                device.tap(snapshot["Undo"])
                time.sleep(1.5)
            check(
                "4×2 scrolled tick shows compact Undo footer cleanly (#437/#440)",
                {"1/6", "Saved", "Undo", lower4x2[0]} <= set(snapshot),
                f"saw {list(snapshot)[:14]}",
            )

        # 4×4 Checklist with 6 items (2 done, 4 open): day/night & EN/zh-CN gallery with overflow cues.
        fake.done[("cu_b", fake.day(0))] = True
        fake.done[("cu_c", fake.day(0))] = True
        resize(device, 0, 700)
        home()
        for language, scheme, name in (
            ("en", "day", "checklist-4x4-day-en"),
            ("en", "night", "checklist-4x4-night-en"),
            ("zh-CN", "day", "checklist-4x4-day-zh-CN"),
            ("zh-CN", "night", "checklist-4x4-night-zh-CN"),
        ):
            fake.language, fake.widgets = language, scheme
            sync()
            device.screenshot(name)
        fake.language, fake.widgets = "en", "day"
        sync()

        def show_page(predicate):
            device.shell("input keyevent KEYCODE_HOME")
            time.sleep(2)
            for _ in range(8):
                hit = device.find(predicate, timeout=2)
                if hit:
                    return hit
                device.shell("input swipe 860 1200 200 1200 300")
                time.sleep(1)
            return None

        # Today's schedule widget: header item count pill (12 items = 5 events + 7 tasks) + edge fade + scrollbar.
        device.pin("Today")
        device.hook("--ez sync true")
        time.sleep(3)
        today_pill = show_page(lambda text: text == "12 items")
        check(
            "Today's schedule shows header count pill (12 items) (#438)",
            today_pill is not None,
            f"saw {seen()}",
        )
        device.screenshot("today-schedule-top")
        today_box = widget_bounds(device, "12 items")
        if today_box:
            swipe_widget(device, today_box, -0.35)
            device.screenshot("today-schedule-midscroll")
        fake.widgets = "night"
        device.hook("--ez sync true")
        time.sleep(3)
        show_page(lambda text: text == "12 items")
        device.screenshot("today-schedule-night")
        fake.language, fake.widgets = "zh-CN", "day"
        device.hook("--ez sync true")
        time.sleep(3)
        zh_pill = show_page(lambda text: text == "12 项")
        check(
            "Today's schedule shows zh-CN header count pill (12 项) (#438)",
            zh_pill is not None,
            f"saw {seen()}",
        )
        device.screenshot("today-schedule-zh-CN")
        fake.language, fake.widgets = "en", "day"
        device.hook("--ez sync true")
        time.sleep(2)

        # Week schedule widget: header count pill (63 items across 7 days) + edge fade + scrollbar, and updates on tick.
        device.pin("Week")
        device.hook("--ez sync true")
        time.sleep(3)
        week_pill = show_page(lambda text: text == "63 items")
        check(
            "Week schedule shows header count pill (63 items across 7 days) (#438)",
            week_pill is not None,
            f"saw {seen()}",
        )
        device.screenshot("week-schedule-day")
        # Ticking a row on Checklist updates Week's today to-do count (2 -> 3 of 7) without a full sync.
        show_page(lambda text: text == "2 of 6 done")
        water = shows("Water the plants", 5)
        if water:
            device.tap(water)
            time.sleep(2)
        show_page(lambda text: text == "63 items")
        week_updated = device.find(
            lambda text: "3 of 7 to-dos done" in text, timeout=10
        )
        check(
            "Week schedule updates today's to-do count immediately after a checklist tick (#440)",
            week_updated is not None,
            f"saw {seen()}",
        )

        # Briefings widget: header count pill (5 sections) + edge fade + scrollbar.
        device.pin("Briefing")
        device.hook("--ez sync true")
        time.sleep(3)
        briefing_pill = show_page(lambda text: text == "5 sections")
        check(
            "Briefings widget shows header count pill (5 sections) (#438)",
            briefing_pill is not None,
            f"saw {seen()}",
        )
        device.screenshot("briefing-day")

        # News widget: header count pill (6 stories) + edge fade + scrollbar.
        device.pin("News")
        device.hook("--ez sync true")
        time.sleep(3)
        news_pill = show_page(lambda text: text == "6 stories")
        check(
            "News widget shows header count pill (6 stories) (#438)",
            news_pill is not None,
            f"saw {seen()}",
        )
        device.screenshot("news-day")
    except (RuntimeError, OSError) as error:
        check("device steps", False, str(error))
    finally:
        server.shutdown()
        (out / "requests.log").write_text(
            "".join(f"{at:.1f} {method} {path}\n" for at, method, path in fake.requests)
        )
        (out / "ticks.log").write_text(
            "".join(f"{mode} {json.dumps(body)}\n" for mode, body in fake.ticks)
        )
    print(f"{sum(results)}/{len(results)} passed; logs and screenshots in {out}")
    return 0 if results and all(results) else 1


if __name__ == "__main__":
    sys.exit(main())
