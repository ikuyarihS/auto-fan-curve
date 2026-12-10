# Symptom text drift check: ConfigStore.Symptoms must equal the "Symptom it fixes" column of HOW-TO-TUNE.md, key by key.
# Run from the repo root: python app/check-symptoms.py  (exit 0 = no drift, 1 = drift, each key printed)
import re, sys, os
root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
md = open(sys.argv[1] if len(sys.argv) > 1 else os.path.join(root, 'HOW-TO-TUNE.md'), encoding='utf-8-sig').read()
cs = open(sys.argv[2] if len(sys.argv) > 2 else os.path.join(root, 'app', 'ConfigStore.cs'), encoding='utf-8-sig').read()
blk = cs[cs.index('Symptoms = new Dictionary'):cs.index('public static string SymptomOf')]
d = dict(re.findall(r'\["(\w+)"\] = "([^"]*)"', blk))
rows = {}
for l in md.split('\n'):
    m = re.match(r'^\| `(\w+)` \|', l)
    if m:
        cells = [c.strip() for c in l.strip().strip('|').split('|')]
        if len(cells) >= 5: rows.setdefault(m.group(1), cells[4])
bad = [k for k, v in d.items() if rows.get(k) != v]
for k in bad: print('DRIFT', k, '| app:', ascii(d[k])[:90], '| guide:', ascii(rows.get(k))[:90])
if not d: print('DRIFT no Symptoms entries parsed'); sys.exit(1)
print('symptoms', len(d), 'drift', len(bad))
sys.exit(1 if bad else 0)
