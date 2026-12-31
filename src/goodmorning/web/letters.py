"""The Letters tab helpers: human-readable week names and date ranges."""

from datetime import date as Date
from datetime import timedelta

ORDINALS = ("First", "Second", "Third", "Fourth", "Fifth")


def week_name(week, today, lang):
    """First week of November, or 11月第1周; the year only when it is not this year's.

    A week belongs to the month of its Thursday, which holds most of its days: Oct 26 – Nov 1 is
    the fifth week of October, Nov 30 – Dec 6 the first week of December."""
    thursday = Date.fromisoformat(week) + timedelta(days=3)
    nth, year = (thursday.day - 1) // 7, thursday.year != Date.fromisoformat(today).year
    if lang == "zh-CN":
        return (
            f"{thursday.year}年" if year else ""
        ) + f"{thursday.month}月第{nth + 1}周"
    return f"{ORDINALS[nth]} week of {thursday:%B}" + (
        f" {thursday.year}" if year else ""
    )


def week_range(week, lang):
    """Oct 19 – 25, or 10月19日 – 25日: a note under the week's name, which carries the year."""
    start = Date.fromisoformat(week)
    end = start + timedelta(days=6)
    if lang == "zh-CN":
        return f"{start.month}月{start.day}日 – " + (
            f"{end.day}日" if end.month == start.month else f"{end.month}月{end.day}日"
        )
    return f"{start:%b} {start.day} – " + (
        str(end.day) if end.month == start.month else f"{end:%b} {end.day}"
    )
