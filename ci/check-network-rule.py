#!/usr/bin/env python3
"""Checks the network rule: StoryFilm uses the internet only to download
models, voices and fonts, and stories never leave the phone.

Fails if:
  - Kotlin/Java code other than Downloader.kt uses networking classes,
  - the Kotlin download hosts differ from Rust's DOWNLOAD_DOMAINS,
  - Rust code uses std::net or sockets,
  - a networking crate (HTTP, TLS, sockets) is in the app's dependencies.
Native engine libraries are checked by ci/check-native-lib.py (no socket
functions). The APK's permissions are checked by ci/build-apk.sh.
"""
import pathlib
import re
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
failed = False


def error(msg):
    global failed
    print(f"::error::{msg}")
    failed = True


# 1. Kotlin and Java: networking only in the downloader.
NET_KT = re.compile(r"\b(java\.net\.|javax\.net\.|HttpURLConnection|HttpsURLConnection|"
                    r"okhttp|Socket\b|ServerSocket|DatagramSocket|WebView|URLConnection|"
                    r"DownloadManager|java\.nio\.channels\.SocketChannel)")
ALLOWED_KT = {"Downloader.kt"}
kt_files = sorted((ROOT / "android").rglob("*.kt")) + sorted((ROOT / "android").rglob("*.java"))
for f in kt_files:
    if "/build/" in str(f):
        continue
    for n, line in enumerate(f.read_text(encoding="utf-8").splitlines(), 1):
        if NET_KT.search(line) and f.name not in ALLOWED_KT:
            error(f"{f.relative_to(ROOT)}:{n} uses the network outside Downloader.kt: {line.strip()}")
print(f"Kotlin/Java: {len(kt_files)} files checked; network code only in {', '.join(sorted(ALLOWED_KT))}.")

# 2. Same download hosts in Kotlin and Rust.
kt = (ROOT / "android/app/src/main/java/app/storyfilm/Downloader.kt").read_text(encoding="utf-8")
rs = (ROOT / "crates/domain/src/models.rs").read_text(encoding="utf-8")
m_kt = re.search(r"ALLOWED_DOMAINS\s*=\s*listOf\(([^)]*)\)", kt)
m_rs = re.search(r"DOWNLOAD_DOMAINS:\s*\[&str;\s*\d+\]\s*=\s*\[([^\]]*)\]", rs)
if not m_kt or not m_rs:
    error("could not find ALLOWED_DOMAINS (Kotlin) or DOWNLOAD_DOMAINS (Rust)")
else:
    kt_hosts = sorted(re.findall(r'"([^"]+)"', m_kt.group(1)))
    rs_hosts = sorted(re.findall(r'"([^"]+)"', m_rs.group(1)))
    print(f"Download hosts: Kotlin {kt_hosts}, Rust {rs_hosts}")
    if kt_hosts != rs_hosts:
        error("Kotlin and Rust download host lists differ")
    if kt_hosts != ["hf.co", "huggingface.co"]:
        error(f"download hosts changed to {kt_hosts}; update this check and docs/DECISIONS.md D15 on purpose")

# 3. Rust code: no sockets.
NET_RS = re.compile(r"\b(std::net|TcpStream|TcpListener|UdpSocket|tokio::net)\b")
rs_files = sorted((ROOT / "crates").rglob("*.rs"))
for f in rs_files:
    for n, line in enumerate(f.read_text(encoding="utf-8").splitlines(), 1):
        if NET_RS.search(line):
            error(f"{f.relative_to(ROOT)}:{n} uses networking in Rust: {line.strip()}")
print(f"Rust: {len(rs_files)} files checked, no sockets.")

# 4. No networking crates in what the app is built from.
NET_CRATES = {"reqwest", "ureq", "hyper", "curl", "curl-sys", "isahc", "surf", "attohttpc",
              "rustls", "native-tls", "openssl", "openssl-sys", "h2", "h3", "quinn",
              "tungstenite", "websocket", "socket2", "mio", "tokio", "async-std", "trust-dns-resolver",
              "hickory-resolver"}
tree = subprocess.run(
    ["cargo", "tree", "-p", "storyfilm-app", "--target", "all", "-e", "normal,build",
     "--prefix", "none", "--format", "{p}", "--locked"],
    cwd=ROOT, check=True, capture_output=True, text=True).stdout
crates = {line.split()[0] for line in tree.splitlines() if line.strip()}
bad = sorted(crates & NET_CRATES)
print(f"Rust dependencies: {len(crates)} crates checked.")
if bad:
    error(f"networking crates in the app: {', '.join(bad)}")

if failed:
    sys.exit(1)
print("Network rule: OK.")
