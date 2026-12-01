import json, sys

def check(baseline, current, max_dnsmos_drop=0.05, max_stoi_drop=0.01):
    problems = []
    for cat, b in baseline.items():
        c = current.get(cat)
        if c is None:
            problems.append(f"{cat}: missing from results")
            continue
        if b["dnsmos"] - c["dnsmos"] > max_dnsmos_drop:
            problems.append(f"{cat}: dnsmos {c['dnsmos']:.3f} < baseline {b['dnsmos']:.3f} - {max_dnsmos_drop}")
        if b["stoi"] - c["stoi"] > max_stoi_drop:
            problems.append(f"{cat}: stoi {c['stoi']:.3f} < baseline {b['stoi']:.3f} - {max_stoi_drop}")
    return problems

if __name__ == "__main__":
    base, cur = (json.load(open(p)) for p in sys.argv[1:3])
    msgs = check(base, cur)
    for m in msgs:
        print("REGRESSION:", m)
    sys.exit(1 if msgs else 0)
