#!/usr/bin/env python3
"""Checks a native library before it goes into the APK.

Usage: check-native-lib.py <lib.so> <ndk dir> <target triple> <min api>

Fails if:
  - a LOAD segment is aligned below 16 KB (Android 15+ 16 KB pages), or
  - a symbol the library needs is not exported by any library it links to
    (for example C++ runtime symbols when libc++ was not linked). Such a
    library builds fine but crashes the app when Android loads it, or
  - it uses network functions. StoryFilm's native code never touches the
    network; only the Kotlin downloader may (see ci/check-network-rule.py).
"""
import os
import re
import subprocess
import sys

so, ndk, triple, api = sys.argv[1:5]
tools = f"{ndk}/toolchains/llvm/prebuilt/linux-x86_64/bin"
sysroot = f"{ndk}/toolchains/llvm/prebuilt/linux-x86_64/sysroot/usr/lib/{triple}"


def run(*args):
    return subprocess.run(args, check=True, capture_output=True, text=True).stdout


failed = False
print(f"Checking {so} ({os.path.getsize(so) / 1e6:.1f} MB)")

needed = re.findall(r"\(NEEDED\)\s+Shared library: \[(.+?)\]", run(f"{tools}/llvm-readelf", "-d", so))
print("Links to:", ", ".join(needed))

aligns = [int(line.split()[-1], 16)
          for line in run(f"{tools}/llvm-readelf", "-lW", so).splitlines()
          if line.strip().startswith("LOAD")]
print("LOAD alignments:", ", ".join(hex(a) for a in aligns))
if any(a < 16384 for a in aligns):
    print("::error::LOAD segment aligned below 16 KB")
    failed = True

provided = set()
for lib in needed:
    path = next((p for p in (f"{sysroot}/{api}/{lib}", f"{sysroot}/{lib}") if os.path.exists(p)), None)
    if path is None:
        print(f"::error::{lib} is not part of the NDK for API {api}; Android cannot load it")
        failed = True
        continue
    for line in run(f"{tools}/llvm-nm", "-D", "--defined-only", path).splitlines():
        provided.add(line.split()[-1].split("@")[0])

undefined = []
for line in run(f"{tools}/llvm-nm", "-D", "--undefined-only", so).splitlines():
    parts = line.split()
    if len(parts) < 2 or parts[-2] in ("w", "v"):  # weak: allowed to be missing
        continue
    undefined.append(parts[-1].split("@")[0])
missing = sorted(s for s in set(undefined) if s not in provided)
print(f"Needs {len(set(undefined))} symbols from other libraries; {len(missing)} not found.")
if missing:
    names = run(f"{tools}/llvm-cxxfilt", *missing[:60]).splitlines()
    for raw, nice in zip(missing[:60], names):
        print(f"  missing: {nice}" + ("" if nice == raw else f"   ({raw})"))
    cxx = sum(1 for s in missing if s.startswith(("_Z", "__cxa", "__gxx", "_Unwind")))
    print(f"::error::{len(missing)} symbols are missing ({cxx} look like C++ runtime symbols). "
          "The app would crash when Android loads the library.")
    failed = True

NETWORK = {"socket", "connect", "bind", "listen", "accept", "accept4", "getaddrinfo",
           "gethostbyname", "gethostbyname2", "gethostbyaddr", "send", "sendto", "sendmsg",
           "recv", "recvfrom", "recvmsg", "socketpair"}
net = sorted(NETWORK & set(undefined))
if net:
    print(f"::error::uses network functions: {', '.join(net)}. Native code must stay offline.")
    failed = True
else:
    print("Network functions: none.")

sys.exit(1 if failed else 0)
