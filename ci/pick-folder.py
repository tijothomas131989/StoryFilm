#!/usr/bin/env python3
"""Taps through Android's folder picker on the emulator, as a person would:
opens "StoryFilm Models", presses "Use this folder", then "Allow".

Used by ci/emulator-test.sh while the app's model test waits for the
picker. Reads the screen with `uiautomator dump`. Stops when the app logs
that the picker returned. Usage: pick-folder.py <output dir>
"""
import os
import re
import subprocess
import sys
import time
import xml.etree.ElementTree as ET

OUT = sys.argv[1] if len(sys.argv) > 1 else "emulator-output"
FOLDER = "StoryFilm Models"
INSIDE_MARK = "stories260K.gguf"


def adb(*args):
    return subprocess.run(["adb", *args], capture_output=True, text=True, timeout=60).stdout


def screen():
    adb("shell", "uiautomator", "dump", "/sdcard/window.xml")
    text = adb("shell", "cat", "/sdcard/window.xml")
    try:
        return ET.fromstring(text[text.index("<?xml"):] if "<?xml" in text else text), text
    except (ET.ParseError, ValueError):
        return None, text


def centre(node):
    m = re.findall(r"\d+", node.get("bounds", ""))
    if len(m) != 4:
        return None
    x1, y1, x2, y2 = map(int, m)
    return (x1 + x2) // 2, (y1 + y2) // 2


def tap(node, why):
    c = centre(node)
    if c:
        print(f"picker: tap {why} at {c}", flush=True)
        adb("shell", "input", "tap", str(c[0]), str(c[1]))


def returned():
    return "model test: folder picker" in adb("logcat", "-d", "-s", "storyfilm:I")


def main():
    os.makedirs(OUT, exist_ok=True)
    for step in range(90):
        time.sleep(1.5)
        if returned():
            print("picker: the app has its folder", flush=True)
            return 0
        root, raw = screen()
        if root is None:
            continue
        with open(os.path.join(OUT, "picker-screen.xml"), "w") as f:
            f.write(raw)
        nodes = list(root.iter("node"))
        if not any("documentsui" in n.get("package", "") or "permissioncontroller" in n.get("package", "")
                   for n in nodes):
            continue
        if step % 5 == 0:
            subprocess.run(f"adb exec-out screencap -p > {OUT}/picker-{step:02d}.png", shell=True)
        texts = [(n.get("text", "") or "").strip() for n in nodes]
        lower = [t.lower() for t in texts]

        # The "Allow StoryFilm to access files in …?" question.
        allow = [n for n, t in zip(nodes, lower) if t == "allow" and n.get("clickable") == "true"]
        if allow:
            tap(allow[0], "Allow")
            continue
        # Inside the folder: our test files show (greyed out).
        if INSIDE_MARK in texts:
            use = [n for n, t in zip(nodes, lower) if t == "use this folder"]
            if use:
                tap(use[0], "Use this folder")
                continue
        # The folder in a list: open it.
        folder = [n for n, t in zip(nodes, texts) if t == FOLDER]
        if folder:
            tap(folder[-1], FOLDER)
            continue
        # Somewhere else: open the phone's storage from the side menu.
        roots = [n for n, t in zip(nodes, lower)
                 if t.startswith("sdk_gphone") or t.startswith("internal storage") or t.startswith("android sdk")]
        if roots:
            tap(roots[0], "the phone's storage")
            continue
        menu = [n for n in nodes if (n.get("content-desc") or "").lower() == "show roots"]
        if menu:
            tap(menu[0], "the side menu")
    print("picker: gave up; see picker-*.png and picker-screen.xml", flush=True)
    return 1


if __name__ == "__main__":
    sys.exit(main())
