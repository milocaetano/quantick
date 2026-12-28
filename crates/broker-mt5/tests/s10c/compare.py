"""What the tests print on this tree against the tree before: red for what got worse."""
import collections, re, sys

def lines(path): return [l.rstrip("\n") for l in open(path, encoding="utf-8", errors="replace")]
new, old = lines("new.txt"), lines("old.txt")
worse = 0

print("===== fixed scenarios")
clean = lambda l: re.sub(r"^FAIL ", "", l)
def fails(ls):
    # A case and its check; the values after it may differ.
    out = {}
    for l in ls:
        if l.startswith("FAIL"):
            case = clean(l)
            m = re.match(r"(.*?: (?:\d+ cancels while wrong|told|cancelled|rests|shown|still blocked|close of|the order|\d+ left|sent|after the right|closes|no \w+ went|\d+ never|cancelled while)|entry after a real close.*?still rests)", case)
            out[re.sub(r": \d+ ", ": N ", m.group(1)) if m else case[:200]] = case
    return out
n, o = fails(new), fails(old)
print("failing checks: new", len(n), "old", len(o), "both", len(n.keys() & o.keys()))
for k in sorted(n.keys() - o.keys()):
    worse += 1
    print("ONLY NEW", n[k][:1500])

print("===== cases")
def cases(ls):
    out = {}
    for l in ls:
        if l.startswith("CASE "):
            name, key, result, rest = l[5:].split(" | ", 3)
            out[(name, key)] = (dict((k, int(v)) for k, v in re.findall(r"([a-z ]+?) (-?\d+)(?:,|$)", result.replace(", ", ",").replace(",", ", ").replace(", ", ",") + ",")), rest)
    return out
n, o = cases(new), cases(old)
n_cases, o_cases = n, o
assert n.keys() == o.keys() and n, (len(n), len(o))
for name in ["unseen", "acknowledged", "too late", "over a restart", "around", "twice", "hidden"]:
    keys = [k for k in n if k[0] == name]
    print(name, len(keys), "cases")
    for what in ["exits taken", "exits taken with a deal unread", "entries taken", "exits left", "all left", "blocked"]:
        up = [k for k in keys if n[k][0][what] > o[k][0][what]]
        down = [k for k in keys if n[k][0][what] < o[k][0][what]]
        print(f"  {what}: cases new {sum(n[k][0][what] > 0 for k in keys)} old {sum(o[k][0][what] > 0 for k in keys)}, more on new {len(up)}, fewer {len(down)}")
        groups = collections.defaultdict(list)
        for k in up:
            parts = k[1].split(", ", 1)[1]
            groups[", ".join(k[1].split(", ")[:3]) if name in ("around", "twice", "hidden") else re.sub(r", (list|deals) \d.*|, (one state|a state each|wrong until the end|deals late|list behind), ", " / ", parts)].append(k)
        for g, ks in sorted(groups.items(), key=lambda g: -len(g[1]))[:12]: print(f"     MORE {len(ks)}x {g}: " + " ; ".join(k[1].split(', ', 1)[1] for k in ks[:40 if name == "too late" else 6]))
        for k in up[:3]: print("     NEW", k[1], "|", n[k][0], n[k][1][:1500], "\n     OLD", o[k][0], o[k][1][:1500])
        if what != "blocked": worse += len(up)
    diff = [k for k in keys if n[k][0]["ends"] != o[k][0]["ends"]]
    print("  net at the end differs:", len(diff), [k[1] for k in diff[:5]])

print("===== random")
def seeds(ls):
    got, logs = collections.defaultdict(dict), {}
    for l in ls:
        if l.startswith("SEED "):
            _, seed, kinds = (l + " ").split(" ", 2)
            for k in kinds.strip().split(", "):
                if k: got[k][int(seed)] = 1
        elif l.startswith("LOG "):
            _, seed, log = l.split(" ", 2); logs[int(seed)] = log
    return got, logs
(n, nl), (o, ol) = seeds(new), seeds(old)
def why(log):
    text = log.split(" || ")[0]
    out = []
    for word, name in [("another login", "another login"), ("list wrong 2", "orders hidden"), ("acknowledged", "acknowledged"), ("restart", "restart"), ("log", "log-in"), ("link back", "link")]:
        if word in text: out.append(name)
    return " + ".join(out) or "none of these"
for kind in sorted(n.keys() | o.keys()):
    a, b = n[kind].keys(), o[kind].keys()
    print(f"{kind}: new {len(a)} old {len(b)}, only new {len(a - b)}, only old {len(b - a)}; first generator new {sum(s <= 80000 for s in a)} old {sum(s <= 80000 for s in b)}")
    only = collections.defaultdict(list)
    for s in sorted(a - b): only[why(nl[s])].append(s)
    lost = collections.Counter(why(ol[s]) for s in b - a)
    for w in sorted(only.keys() | lost.keys(), key=lambda w: -len(only[w])):
        ss = only[w]
        print(f"   {w}: only new {len(ss)}, only old {lost[w]}; {ss[:40]}")
        if kind == "left" and ("another login" in w or "orders hidden" in w): ss = sorted(ss, key=lambda s: len(nl[s]))[:1]
        elif "VIOLATION" not in kind and "GAP" == kind[-3:]: ss = sorted(ss, key=lambda s: len(nl[s]))[:1]
        else: ss = sorted(ss, key=lambda s: len(nl[s]))[:8]
        for s in ss: print("      LOG", s, nl[s][:2600])
bad = len(n["taken VIOLATION"])
for s in sorted(n["taken VIOLATION"]): print("VIOLATION", s, nl[s], "\n  OLD", ol.get(s))
for (name, key), (what, rest) in n_cases.items():
    if name not in ("around", "twice", "hidden") and (what["exits taken"] or what["exits taken with a deal unread"]): print("TAKEN", name, key, what, rest, "\n  OLD", o_cases[(name, key)][0])
for (name, key), (_, rest) in n_cases.items():
    if name == "too late" and "it fills" in rest and "side 1," in key: print("THEN", key, rest.split(" || ")[0])
def ranges(keys):
    get = lambda pattern: sorted({int(re.search(pattern, k)[1]) for k in keys})
    return f"deal late {get(r'deal (\d+) late')}, list behind {get(r'list (\d+) behind')}, acknowledged at {get(r'acknowledged at (\d+)')}"
for what in ["exits taken", "exits taken with a deal unread", "exits left"]:
    groups = collections.defaultdict(list)
    for (name, key), (got, rest) in n_cases.items():
        if name == "around" and got[what]: groups[", ".join(key.split(", ")[:-4])].append(key)
    print(f"AROUND {what}: {sum(map(len, groups.values()))} cases on new")
    for g, ks in sorted(groups.items()):
        same = sum(o_cases[("around", k)][0][what] > 0 for k in ks)
        print(f"  {g}: {len(ks)} on new, old has {same} of them; {ranges(ks)}")
    if what == "exits taken with a deal unread": continue
    best = lambda k: (sum(map(int, re.findall(r"(?:deal|list) (\d+)", k))), len(k))
    stories = collections.defaultdict(list)
    for ks in groups.values():
        for k in ks: stories[(k.split(", ")[0], o_cases[("around", k)][0][what] > 0)].append(k)
    for (story, was), ks in stories.items():
        for k in sorted(ks, key=best)[:3]: print("  EXAMPLE", "both trees" if was else "ONLY NEW", k, n_cases[("around", k)][0], n_cases[("around", k)][1][:900])
for (name, key), (got, rest) in n_cases.items():
    if name in ("around", "twice", "hidden", "acknowledged", "unseen"):
        for what in ["exits taken", "exits taken with a deal unread", "exits left"]:
            if got[what]: print(f"KEY {what} | {'old too' if o_cases[(name, key)][0][what] else 'only new'} | brief {got.get('brief', 0)} | {name} | {key} | {rest[:rest.index(' | sent')][:420]}")
for family in ["twice", "hidden"]:
    for what in ["exits taken", "exits taken with a deal unread", "exits left"]:
        ks = [k for k in n_cases if k[0] == family and n_cases[k][0][what]]
        never = lambda k: "never" in k[1]
        also = lambda k: o_cases[k][0][what] > 0
        print(f"{family.upper()} {what}: {len(ks)} on new; a deal never read in {sum(map(never, ks))}; old has {sum(map(also, ks))} of them; only new with all deals read: {sum(not never(k) and not also(k) for k in ks)}")
        groups = collections.defaultdict(list)
        for k in ks: groups[(k[1].split(", ")[0] if family == "hidden" else k[1].split(" ")[0], re.search(r"acknowledgement, (.*?) after \d+, list", k[1])[1], "never" if never(k) else "all read", "both trees" if also(k) else "ONLY NEW")].append(k)
        size = lambda k: (sum(int(v) for v in re.findall(r"(\d+) (?:late|behind)", k[1])), "+0" not in k[1], len(k[1]))
        for g, some in sorted(groups.items()):
            print("  ", len(some), g)
            for k in sorted(some, key=size)[:1 if what == "exits taken with a deal unread" else 2]: print("     EXAMPLE", k[1], n_cases[k][0], n_cases[k][1][:900])
listed = [439, 990, 1008, 2262, 4432, 39511, 113980, 77425, 77701]
for s in listed: print("LISTED", s, "new", [k for k in n if s in n[k]], "old", [k for k in o if s in o[k]])
print("random after 120,000, new and old:", {k: (sum(s > 120000 for s in n[k]), sum(s > 120000 for s in o[k])) for k in sorted(n.keys() | o.keys())})
print("exits taken on a wrong list with every deal told, new:", bad)
print("===== WORSE", worse, "violations", bad)
sys.exit(1 if worse or bad else 0)
