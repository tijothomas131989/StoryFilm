#!/usr/bin/env python3
"""Reports what takes space in the APK and fails if it grew too much.

Usage: ci/apk-size.py <apk> <abi>

The size budget is in ci/apk-size.json: the APK size from the last time we
made it smaller. The check fails when the APK is more than 10% bigger than
that. If a change really needs the room, raise the number in the same pull
request and say why.
"""
import json
import os
import sys
import zipfile

GROWTH_ALLOWED = 0.10
BUDGET_FILE = os.path.join(os.path.dirname(os.path.abspath(__file__)), "apk-size.json")


def mb(n):
    return f"{n / 1e6:.1f} MB"


def main():
    apk, abi = sys.argv[1], sys.argv[2]
    total = os.path.getsize(apk)
    groups = {}
    libs = []
    with zipfile.ZipFile(apk) as z:
        for info in z.infolist():
            name = info.filename
            if name.startswith("lib/"):
                libs.append((name.rsplit("/", 1)[-1], info.file_size, info.compress_size))
                continue
            if name.endswith(".dex"):
                key = "Kotlin code (dex)"
            elif name.startswith("res/") or name == "resources.arsc":
                key = "Resources"
            elif name.startswith("META-INF/"):
                key = "Signature"
            else:
                key = "Other"
            size, packed = groups.get(key, (0, 0))
            groups[key] = (size + info.file_size, packed + info.compress_size)

    rows = [(n, s, p) for n, s, p in sorted(libs, key=lambda r: -r[1])]
    rows += [(k, s, p) for k, (s, p) in sorted(groups.items(), key=lambda r: -r[1][0])]
    lines = [f"| Part | Size | In the APK |", "|---|---:|---:|"]
    for name, size, packed in rows:
        lines.append(f"| {name} | {mb(size)} | {mb(packed)} |")
    lines.append(f"| **APK ({abi})** | | **{mb(total)}** ({total} bytes) |")

    with open(BUDGET_FILE) as f:
        budget = json.load(f).get(abi)
    if budget is None:
        print(f"::error::No size budget for {abi} in ci/apk-size.json")
        return 1
    limit = int(budget * (1 + GROWTH_ALLOWED))
    lines.append("")
    lines.append(f"Budget: {mb(budget)} + 10% = {mb(limit)} (ci/apk-size.json).")

    text = "\n".join(lines)
    print(text)
    summary = os.environ.get("GITHUB_STEP_SUMMARY")
    if summary:
        with open(summary, "a") as f:
            f.write(f"### APK size ({abi})\n\n{text}\n\n")

    if total > limit:
        print(f"::error::The {abi} APK is {mb(total)}, more than 10% over its budget of "
              f"{mb(budget)}. Find what grew in the table above. If the growth is needed, "
              f"raise the number in ci/apk-size.json and say why in the commit.")
        return 1
    print(f"APK size OK: {mb(total)} of at most {mb(limit)}.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
