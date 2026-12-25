"""Which .rs files of a crate its module tree does not reach.

This fork keeps its own flat files beside upstream's split modules; the split files are references for porting and are
declared nowhere. This tool lists them, so a crate's AGENTS.md can say exactly what is not wired:

    python -X utf8 scripts\\unwired-modules.py plugins\\topbar            # grouped by folder
    python -X utf8 scripts\\unwired-modules.py plugins\\topbar --md       # the one-line form used in AGENTS.md
    python -X utf8 scripts\\unwired-modules.py --all                      # every crate that has such files

A start is src/main.rs, src/lib.rs, src/bin/*.rs, src/bin/*/main.rs and every [[bin]] / [[test]] path of Cargo.toml.
"""
import os
import re
import sys
import tomllib

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
MOD = re.compile(r'(?:#\[path\s*=\s*"([^"]+)"\]\s*)?(?:#\[[^\]\n]*\]\s*)*(?:pub(?:\([^)]*\))?\s+)?mod\s+([A-Za-z_][A-Za-z0-9_]*)\s*;')
CRATES = ["plugins/topbar", "plugins/rust-explorer", "plugins/rust-settings", "plugins/rtaskmgr-win32", "plugins/rust-search",
          "plugins/rs-shell", "plugins/wiztree", "plugins/photoview", "plugins/wintools", "plugins/debloat", "plugins/rs-du",
          "plugins/rust-shortcuts", "ReShell", "common", "."]


def resolve(cur, name, path):
    d, f = os.path.split(cur)
    if path:
        p = os.path.normpath(os.path.join(d, path))
        return p if os.path.isfile(p) else os.path.join(p, "mod.rs")
    base = d if f in ("mod.rs", "main.rs", "lib.rs") else os.path.join(d, f[:-3])
    for c in (os.path.join(base, name + ".rs"), os.path.join(base, name, "mod.rs")):
        if os.path.isfile(c):
            return c
    return None


def reach(start):
    seen, todo = set(), [os.path.normpath(start)]
    while todo:
        cur = todo.pop()
        if cur in seen or not os.path.isfile(cur):
            continue
        seen.add(cur)
        text = re.sub(r"//[^\n]*", "", open(cur, encoding="utf-8", errors="replace").read())
        for m in MOD.finditer(text):
            n = resolve(cur, m.group(2), m.group(1))
            if n:
                todo.append(os.path.normpath(n))
    return seen


def starts(root):
    src = os.path.join(root, "src")
    out = [p for p in (os.path.join(src, "main.rs"), os.path.join(src, "lib.rs")) if os.path.isfile(p)]
    b = os.path.join(src, "bin")
    if os.path.isdir(b):
        for n in sorted(os.listdir(b)):
            p = os.path.join(b, n)
            if n.endswith(".rs"):
                out.append(p)
            elif os.path.isfile(os.path.join(p, "main.rs")):
                out.append(os.path.join(p, "main.rs"))
    man = os.path.join(root, "Cargo.toml")
    if os.path.isfile(man):
        data = tomllib.load(open(man, "rb"))
        for t in data.get("bin", []) + data.get("test", []):
            if t.get("path"):
                out.append(os.path.normpath(os.path.join(root, t["path"])))
    return out


def unwired(root):
    got = set()
    for s in starts(root):
        got |= reach(s)
    everything = set()
    for d, _, fs in os.walk(os.path.join(root, "src")):
        everything |= {os.path.normpath(os.path.join(d, f)) for f in fs if f.endswith(".rs")}
    lost = sorted(os.path.relpath(p, os.path.join(root, "src")).replace("\\", "/")[:-3] for p in everything - got)
    top = [p for p in lost if "/" not in p]
    groups = {}
    for p in lost:
        if "/" in p:
            d, n = p.rsplit("/", 1)
            groups.setdefault(d, []).append(n)
    return len(got), top, groups


def show(root, md):
    got, top, groups = unwired(root)
    if not top and not groups:
        return
    if md:
        parts = []
        if top:
            parts.append("the %d files at the top of `src/` (%s)" % (len(top), ", ".join("`%s.rs`" % p for p in top)))
        for d in sorted(groups):
            parts.append("`%s/` (%s)" % (d, ", ".join("`%s`" % n for n in sorted(groups[d]))))
        print("Not reached from the crate root (%d reached): %s." % (got, "; ".join(parts)))
        return
    print("%s: %d reached, %d not" % (root, got, len(top) + sum(len(v) for v in groups.values())))
    if top:
        print("  src/: " + ", ".join(top))
    for d in sorted(groups):
        print("  src/%s/: %s" % (d, ", ".join(sorted(groups[d]))))


if __name__ == "__main__":
    args = [a for a in sys.argv[1:] if not a.startswith("--")]
    md = "--md" in sys.argv
    todo = CRATES if "--all" in sys.argv else args
    if not todo:
        sys.exit(__doc__)
    for c in todo:
        show(os.path.join(ROOT, c), md)
