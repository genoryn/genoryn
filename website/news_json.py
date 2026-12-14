"""Writes apps/krypton-wallet/src/news.json: the latest releases of updates.py for the wallet's
Updates page. The wallet embeds the file when it is built, so the page needs no network request.

Run it after a release is added to updates.py and before the wallet is built:

    python website/news_json.py           writes the file
    python website/news_json.py --check   exits with 1 when the file differs from updates.py
"""
import datetime
import json
import pathlib
import re
import sys

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import updates  # noqa: E402

OUT = pathlib.Path(__file__).resolve().parent.parent / "apps" / "krypton-wallet" / "src" / "news.json"
LATEST = 30


def releases():
    out = []
    for u in updates.UPDATES:
        if "v" not in u:
            continue
        if not re.fullmatch(r"\d+\.\d+\.\d+", u["v"]):
            raise SystemExit(f"updates.py: {u['v']!r} is not a version like 1.0.69")
        datetime.date.fromisoformat(u["date"])
        items = []
        for i in u["items"]:
            tag, text = i if isinstance(i, tuple) else ("", i)
            if tag and tag not in updates.CATEGORIES:
                raise SystemExit(f"updates.py {u['v']}: unknown kind {tag!r}")
            items.append({"tag": tag, "text": text})
        out.append({"version": u["v"], "date": u["date"], "title": u["title"],
                    "tags": list(u.get("tags", [])), "items": items})
        if len(out) == LATEST:
            break
    return out


def render():
    return json.dumps({"releases": releases()}, ensure_ascii=False, indent=1) + "\n"


def main():
    text = render()
    if "--check" in sys.argv[1:]:
        old = OUT.read_text(encoding="utf-8") if OUT.exists() else ""
        if old != text:
            print(f"{OUT} is out of date: run python website/news_json.py")
            return 1
        print(f"{OUT} is up to date")
        return 0
    OUT.write_text(text, encoding="utf-8", newline="\n")
    print(f"wrote {OUT} ({len(releases())} releases)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
