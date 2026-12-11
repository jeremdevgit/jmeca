#!/usr/bin/env python3
"""Builds public/obdex.json.gz (gzip, read with DecompressionStream), a compact offline subset of OBDex (CC0-1.0).

Source: https://github.com/foerbsnavi/OBDex (data: CC0-1.0, see LICENSE-DATA there), generic.min.json
published at https://foerbsnavi.github.io/OBDex/generic.min.json (repository commit pinned below).
Usage: python3 scripts/build-obdex.py [path/to/generic.min.json]
Row layout: [code, [title en, de], [description en, de], [causes en, de], [symptoms en, de], [min EUR, max EUR] | null, flags bitmask]
flags: 1 = MIL, 2 = emissions relevant, 4 = limp mode possible
"""
import gzip, hashlib, json, re, sys, urllib.request
URL = "https://foerbsnavi.github.io/OBDex/generic.min.json"
COMMIT = "9ba1ffa095f3140d9e21b985b322ddea3134bb60"
def cut(text, n):
    text = text.strip()
    if len(text) <= n: return text
    head = text[:n]
    m = list(re.finditer(r"[.!?](\s|$)", head))
    if m and m[-1].end() > n * 0.5: return head[:m[-1].end()].strip()
    return head.rsplit(" ", 1)[0] + "…"
def main():
    raw = open(sys.argv[1], "rb").read() if len(sys.argv) > 1 else urllib.request.urlopen(URL).read()
    data = json.loads(raw)
    rows = []
    for c in sorted(data, key=lambda c: c["code"]):
        f = c.get("flags") or {}
        cost = (c.get("repair") or {}).get("estimated_cost_eur")
        causes = [x["label"] for x in c.get("common_causes", [])[:3]]
        syms = c.get("symptoms", [])[:2]
        rows.append([
            c["code"],
            [c["title"]["en"], c["title"]["de"]],
            [cut(c["description"]["en"], 240), cut(c["description"]["de"], 240)],
            [" · ".join(x["en"] for x in causes), " · ".join(x["de"] for x in causes)],
            [" · ".join(s["en"] for s in syms), " · ".join(s["de"] for s in syms)],
            cost if cost and len(cost) == 2 else None,
            (1 if f.get("mil") else 0) | (2 if f.get("emissions_relevant") else 0) | (4 if f.get("limp_mode_possible") else 0),
        ])
    out = json.dumps({"source": "OBDex " + COMMIT[:7], "license": "CC0-1.0", "codes": rows}, ensure_ascii=False, separators=(",", ":"))
    blob = gzip.compress(out.encode("utf-8"), 9, mtime=0)
    open("public/obdex.json.gz", "wb").write(blob)
    print(len(rows), "codes", len(blob) // 1024, "Kio gzip", "source sha256", hashlib.sha256(raw).hexdigest())
main()
