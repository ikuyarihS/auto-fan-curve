"""Collects the licence texts a release of the Rust programs must ship.

    py -3 tools/licences.py --out <folder>     (in rust/, after cargo fetch)

Writes CRATES.txt: every crate that is compiled in (Windows, x86_64), its licence and its texts. A crate that ships no
text gets the standard text of the licence it names. Exit 1 when a crate names a licence without a text here. The Rust
standard library's own notices are copied next to it from the toolchain.
"""
import argparse, json, os, re, shutil, subprocess, sys

NAMES = re.compile(r"^(LICEN[SC]E|COPYING|NOTICE|UNLICENSE|COPYRIGHT)", re.I)
# a crate without a text: these licences allow shipping the standard text (first match wins)
STANDARD = ["Apache-2.0", "BSL-1.0"]


def read(p):
    with open(p, encoding="utf-8", errors="replace") as f:
        return f.read().replace("\r\n", "\n").strip() + "\n"


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--out", required=True)
    out = ap.parse_args().out
    os.makedirs(out, exist_ok=True)
    meta = json.loads(subprocess.run(["cargo", "metadata", "--locked", "--format-version", "1", "--filter-platform", "x86_64-pc-windows-gnu"], check=True, capture_output=True).stdout)
    used = {n["id"] for n in meta["resolve"]["nodes"]}
    own = meta["resolve"]["root"]
    crates = sorted((p for p in meta["packages"] if p["id"] in used and p["id"] != own), key=lambda p: (p["name"], p["version"]))
    docs = os.path.join(subprocess.run(["rustc", "--print", "sysroot"], check=True, capture_output=True, text=True).stdout.strip(), "share", "doc", "rust")
    texts = {}
    for p in crates:
        d = os.path.dirname(p["manifest_path"])
        texts[p["id"]] = [(f, read(os.path.join(d, f))) for f in sorted(os.listdir(d)) if NAMES.match(f) and os.path.isfile(os.path.join(d, f))]
    standard = {"Apache-2.0": read(os.path.join(docs, "licenses", "Apache-2.0.txt"))}
    for p in crates:  # the Boost text comes from a crate that is under it alone and ships it
        if p["license"] == "BSL-1.0" and texts[p["id"]]:
            standard["BSL-1.0"] = texts[p["id"]][0][1]
    bad, parts, seen = [], [], {}
    for p in crates:
        t = texts[p["id"]]
        if not t:
            name = next((s for s in STANDARD if s in (p["license"] or "") and s in standard), None)
            if not name:
                bad.append(f"{p['name']} {p['version']}: {p['license']}, no text")
                continue
            t = [(f"standard text of {name}", standard[name])]
        who = f"{p['name']} {p['version']}"
        head = [f"{'=' * 100}", who, f"Licence: {p['license']}"]
        if p.get("authors"):
            head.append("Authors: " + ", ".join(p["authors"]))
        if p.get("repository"):
            head.append("Source: " + p["repository"])
        body = []
        for f, s in t:
            if s in seen:
                body.append(f"--- {f}: the same text as {seen[s]}")
            else:
                seen[s] = f"{who}, {f}"
                body.append(f"--- {f}\n{s}")
        parts.append("\n".join(head) + "\n\n" + "\n".join(body) + "\n")
    if bad:
        print("\n".join(bad), file=sys.stderr)
        return 1
    with open(os.path.join(out, "CRATES.txt"), "w", encoding="utf-8", newline="\n") as f:
        f.write(f"The {len(parts)} crates compiled into fan-curve.exe and FanCurveApp.exe, with their licences.\n\n" + "\n".join(parts))
    shutil.copy(os.path.join(docs, "COPYRIGHT-library.html"), os.path.join(out, "RUST-STANDARD-LIBRARY.html"))
    print(f"{len(parts)} crates, {len(seen)} texts")
    return 0


sys.exit(main())
