"""Manual secretary trials: I supply the brains, the script supplies the plumbing.

Each command runs the case's private engine (its sessions persist in DIR/engine) until it settles.
Setup once per worktree state (paths beneath /var/tmp/goodmorning-trials/<checkout>/):
  PY tests/benchmarks/manual_trial.py --setup --source /var/tmp/goodmorning-trials/<checkout>/manual-src
Per case+model (fresh synthetic runtime, fresh session, never production):
  PY tests/benchmarks/manual_trial.py --dir /var/tmp/goodmorning-trials/<checkout>/manual-yuka/A-deepseek --model deepseek-flash --language zh-CN --send "11月初提醒我和若熙确定北京行程"
  python3 tests/benchmarks/manual_trial.py --dir ... --reply-form frm_ID '{"q0": "..."}'
  python3 tests/benchmarks/manual_trial.py --dir ... --records
  python3 tests/benchmarks/manual_trial.py --dir ... --messages
"""

import argparse
import json
import shutil
import sys
import time
import uuid
from contextlib import contextmanager
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "src"))
sys.path.insert(0, str(ROOT / "tests"))
from benchmarks import trial_engine
from benchmarks.trial_engine import TrialBridge
from goodmorning.records.inbox_store import initialize
from goodmorning.web import language, models
from goodmorning.web.briefing_server import BrowserApp


@contextmanager
def context(lang, selected):
    a = language.CURRENT.set(lang)
    b = models.CURRENT.set(selected)
    try:
        yield
    finally:
        language.CURRENT.reset(a)
        models.CURRENT.reset(b)


def load(args):
    directory = Path(args.dir)
    state_file = directory / "chat.json"
    state = json.loads(state_file.read_text()) if state_file.exists() else {}
    return directory, state, state_file


def snapshot(app, chat, lang, selected):
    with context(lang, selected):
        return app.chats.status(chat)


def settle(app, chat, lang, selected, label="request"):
    deadline = time.monotonic() + 420
    while time.monotonic() < deadline:
        status = snapshot(app, chat, lang, selected)
        print(
            "state:",
            status["state"],
            "| forms:",
            len(status.get("forms", [])),
            "| permissions:",
            len(status.get("permissions", [])),
            flush=True,
        )
        if status["state"] in ("idle", "waiting", "uncertain", "unavailable"):
            for form in status.get("forms", []):
                print(
                    "FORM",
                    form["id"],
                    "::",
                    json.dumps(form, ensure_ascii=False)[:2000],
                    flush=True,
                )
            if status["state"] in ("uncertain", "unavailable"):
                print(
                    "WARNING: delivery uncertain; inspect transcript before retrying",
                    flush=True,
                )
            return status
        time.sleep(5)
    raise TimeoutError(label + " did not settle in seven minutes")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--setup", action="store_true")
    parser.add_argument("--source")
    parser.add_argument("--dir")
    parser.add_argument("--model", default="muse-ember")
    parser.add_argument("--language", default="zh-CN", choices=("en", "zh-CN"))
    parser.add_argument(
        "--timezone",
        default="Asia/Shanghai",
        help="profile timezone of a new case, e.g. one now between 00:00 and 04:00",
    )
    group = parser.add_mutually_exclusive_group()
    group.add_argument("--send")
    group.add_argument("--status", action="store_true")
    group.add_argument("--reply-form", nargs=2, metavar=("FORM", "JSON"))
    group.add_argument("--records", action="store_true")
    group.add_argument("--messages", action="store_true")
    args = parser.parse_args()
    source = trial_engine.private_output(
        parser, args.source or trial_engine.task_root() / "manual-src"
    )
    if args.setup:
        if source.exists():
            shutil.rmtree(source)
        trial_engine.copy_release(source)
        print("source ready:", source)
        return
    directory, state, state_file = load(args)
    trial_engine.private_output(parser, directory)
    runtime = directory / "account"
    lang, selected = args.language, args.model
    if args.send and not state:
        runtime.mkdir(parents=True, mode=0o700, exist_ok=True)
        (runtime / "profile.md").write_text(
            f"city: Shanghai, CN\ntimezone: {args.timezone}\nnews_country: CN\n"
            "secretary_language: Chinese\nsecretary_name: Nora\ncalendar_source: custom\n"
        )
        (runtime / "browser-policy.json").write_text(
            json.dumps(
                {
                    key: False
                    for key in (
                        "calendar_sync",
                        "publisher_images",
                        "news_acknowledgement",
                    )
                }
            )
        )
        initialize(runtime)
        chat = uuid.uuid4().hex
        state = {"chat": chat, "lang": lang, "model": selected}
        state_file.write_text(json.dumps(state))
    bridge = TrialBridge(trial_engine.Engine(source, runtime).start())
    app = BrowserApp(runtime, bridge)
    chat = state["chat"]
    if args.send:
        ask = args.send
        with context(lang, selected):
            if chat not in app.chats.items:
                app.chats.start({"id": chat, "mode": "secretary", "text": ask})
            else:
                app.chats.send(chat, {"id": uuid.uuid4().hex, "text": ask})
        print("sent; chat", chat, flush=True)
        settle(app, chat, lang, selected, "request")
    elif args.status:
        status = snapshot(app, chat, lang, selected)
        print(
            "state:",
            status["state"],
            "| forms:",
            len(status.get("forms", [])),
            "| permissions:",
            len(status.get("permissions", [])),
        )
        for form in status.get("forms", []):
            print("FORM", form["id"], "::", json.dumps(form, ensure_ascii=False)[:2000])
    elif args.reply_form:
        form_id, values = args.reply_form
        with context(lang, selected):
            receipt = app.chats.reply(
                chat, "form", form_id, {"answer": json.loads(values)}
            )
        print("replied:", json.dumps(receipt, ensure_ascii=False)[:300], flush=True)
        settle(app, chat, lang, selected, "answer")
    elif args.records:
        from goodmorning.records.inbox_store import InboxStore
        from goodmorning.records.task_store import TaskStore

        inbox = InboxStore(runtime)
        try:
            for task in TaskStore(inbox).all():
                print(
                    task["id"],
                    "rev",
                    task["revision"],
                    "|",
                    task.get("title"),
                    "|",
                    (task.get("detail") or "")[:120],
                    "|",
                    task.get("status"),
                    "|",
                    json.dumps(task.get("repeat"), ensure_ascii=False),
                    "|",
                    task.get("planned_date"),
                    "|",
                    task.get("due_date"),
                )
            print("--- entries ---")
            for entry in inbox.list()["items"]:
                print(
                    entry["id"],
                    entry["kind"],
                    entry["status"],
                    "|",
                    (entry.get("summary") or "")[:80],
                )
        finally:
            inbox.close()
        try:
            from goodmorning.records.inbox_store import InboxStore
            from goodmorning.records.task_store import TaskStore

            inbox = InboxStore(runtime, write=False)
            try:
                store = TaskStore(inbox)
                for rule in store.all():
                    if rule.get("status") == "cancelled" or not rule.get("repeat"):
                        continue
                    print(
                        "CUSTOM",
                        rule["id"],
                        "|",
                        rule.get("title"),
                        "|",
                        json.dumps(rule.get("repeat"), ensure_ascii=False),
                    )
            finally:
                inbox.close()
        except ValueError as error:
            print("no task store:", error)
    elif args.messages:
        with context(lang, selected):
            status = app.chats.status(chat)
        for message in status.get("messages", [])[-8:]:
            print(f"[{message.get('role')}]", (message.get("text") or "")[:1200])
            print("---")


if __name__ == "__main__":
    main()
