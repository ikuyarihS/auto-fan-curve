"""Compares the Rust control program with fan-curve.ps1: the same simulated input through both, every log line and every
file they write side by side. No hardware, no admin, temp folders only.

  py -3 tests/rust_compare.py --exe <fan-curve.exe> [--only <text>] [--day <thermal-log.csv>] [--jobs 6] [--work <dir>]
                             [--script <fan-curve.ps1>]

exit 0 = no difference that is not in EXPLAINED below. --day replays a recorded thermal log (time, cpu, gpu, gpuLoad) at
one poll per 3 s, once per header and once on the single curve, in quarters. The start time of both programs is fixed: the script runs
from a temp copy whose one line "$script:simNow = Get-Date" is replaced; the Rust program reads FANCURVE_SIM_START.

The Rust program has the corrections of 2026-12-24 (a lost reading goes on counting, an unread sensor never lets go of a
ceiling, the learner takes nothing off meanwhile). A script without all of them decides differently on purpose once a
reading is missing: such a case is shown as INTENDED and does not count (tests/rust_faults.py unread_never_slower holds the
rule: never slower). With --script <a corrected fan-curve.ps1> --strict it counts.

Since 2.3.0 a short spike keeps the fan fast for seconds, not minutes ("spikeC" in the config; tests/rust_spike.py). The
cases here run with spikeC 0, which is every reading counted as the script does it. The sentence why="..." has words of its
own now; the numbers behind it (whyv="...") are compared.
"""
import argparse, concurrent.futures as cf, csv, json, os, random, re, shutil, subprocess, sys, tempfile, time

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
START = '2026-01-05T08:00:00'
FILES = ['fan-status.json', 'fan-auto.json', 'fan-learn.json', 'fan-health.json', 'hardware.json', 'fan-curve.json', 'fan-control.json']

# differences that are wanted; each is (pattern on a log line, why). The pattern's lines are left out on both sides
EXPLAINED = [
    (r' headers: .* (set to 100% instead|could not be set to 100% either)$', 'new: a header the board does not take back is run at 100% (with the mock: set line before it)'),
]
# cosmetic, made equal in norm(): PowerShell prints a default ceiling as "85.0 C" and a configured one as "85 C", the
# Rust program always "85 C"; the wording of a JSON error; pid, admin and folder names


def flat(s):
    """a default number the script prints as 20.0 or +10.0, the Rust program as 20 or +10"""
    return re.sub(r'(for \d+)\.0( s\))', r'\1\2', re.sub(r'(at the profile limit [+-]?\d+)\.0(%)', r'\1\2', s))


def norm(line, d):
    s = line.replace(d, '<dir>').replace(d.replace('/', '\\'), '<dir>')
    s = re.sub(r'start pid=\d+ admin=\w+ cpu=\w+', 'start pid=N', s)
    s = re.sub(r'(ceiling CPU \d+)\.0( C, GPU \d+)(?:\.0)?( C)', r'\1\2\3', s)
    s = re.sub(r'(ceiling CPU \d+ C, GPU \d+)\.0( C)', r'\1\2', s)
    # the Rust program knows one backend more
    s = s.replace('unknown (auto, razer, thinkpad, lhm or none)', 'unknown (auto, razer, lhm or none)')
    s = flat(s)
    # since 2.3.0 the sentence for the window has its own words
    s = re.sub(r' why="[^"]*"', ' why="..."', s)
    # the two JSON readers word the same refusal differently
    s = re.sub(r'(reload refused, the last good headers keep running \(read again each poll until fixed\): )(?!headers not valid|the config is not).*', r'\1<json error>', s)
    s = re.sub(r'(unreadable \().*(\): (?:learning|every header|the baselines))', r'\1<json error>\2', s)
    s = re.sub(r'(headers: error: Invalid JSON).*', r'\1', s)
    s = re.sub(r'Exception calling "SetDefault" with "0" argument\(s\): "(.*)"$', r'\1', s)
    s = re.sub(r'(unreadable, the last (?:good profiles|settings) stay: ).*', r'\1<json error>', s)
    return s


def near(a, b, p=''):
    if isinstance(a, dict) and isinstance(b, dict):
        # '' or ':': the script writes an empty warning entry when there is no warning yet
        ka, kb = {k.lower(): k for k in a if k.strip(':')}, {k.lower(): k for k in b if k.strip(':')}
        if p == 'fan-auto.json':
            kb.pop('last', None)
            kb.pop('lost', None)
            # since 2.0.6 the reading of the last poll too, so it is written at more polls than the script writes it
            kb.pop('now', None)
            if 'at' in ka and 'at' in kb and str(b[kb['at']]) >= str(a[ka['at']]):
                ka.pop('at'), kb.pop('at')
        if p == 'fan-learn.json':
            # says that no short spike made its floors
            kb.pop('spikes', None)
        return ka.keys() == kb.keys() and all(k in ('pid', 'note') or near(a[ka[k]], b[kb[k]]) for k in ka)
    if isinstance(a, list) and isinstance(b, list):
        return len(a) == len(b) and all(near(x, y) for x, y in zip(a, b))
    if isinstance(a, (int, float)) and isinstance(b, (int, float)) and not isinstance(a, bool) and not isinstance(b, bool):
        return abs(a - b) <= 1e-9 * max(1, abs(a), abs(b))
    if isinstance(a, str) and isinstance(b, str):
        return flat(a) == flat(b)
    return a == b


def where(a, b, p=''):
    """the first place two JSON values differ"""
    if isinstance(a, dict) and isinstance(b, dict):
        for k in list(a) + [k for k in b if k not in a]:
            if k in ('pid', 'note'):
                continue
            if k not in a or k not in b:
                return '%s.%s only on one side' % (p, k)
            if not near(a[k], b[k]):
                return where(a[k], b[k], p + '.' + k)
    if isinstance(a, list) and isinstance(b, list) and len(a) == len(b):
        for i, (x, y) in enumerate(zip(a, b)):
            if not near(x, y):
                return where(x, y, '%s[%d]' % (p, i))
    return '%s: old %s | new %s' % (p, json.dumps(a)[:160], json.dumps(b)[:160])


class Case:
    def __init__(self, name, cfg=None, fixture=None, load=None, args=(), files=None, laptop=False, step=None):
        self.name, self.cfg, self.fixture, self.load, self.args = name, cfg, fixture, load, list(args)
        self.files, self.laptop, self.step = files or {}, laptop, step

    def loses(self):
        """a CPU or GPU reading is missing somewhere, after one that was there"""
        f = self.fixture if not isinstance(self.fixture, str) else json.load(open(self.fixture, encoding='utf-8-sig'))
        t = (f or {}).get('temps') or []
        return any(any(r.get(k) is None for r in t) and any(r.get(k) is not None for r in t) for k in ('cpu', 'gpu')) or ',-' in ' '.join(self.args)

    def run(self, work, script, exe, keep, reuse):
        out = {}
        procs = []
        for side in ('old', 'new'):
            d = os.path.join(work, re.sub(r'\W+', '-', self.name), side)
            if side == 'old' and reuse and os.path.exists(os.path.join(d, 'exit.txt')):
                procs.append((side, d, None, None))
                continue
            shutil.rmtree(d, ignore_errors=True)
            os.makedirs(d)
            cp = os.path.join(d, 'fan-curve.json')
            for n, v in dict(self.files, **({'fan-curve.json': dict(self.cfg, spikeC=0)} if self.cfg is not None else {})).items():
                with open(os.path.join(d, n), 'w', encoding='utf-8', newline='') as f:
                    f.write(v if isinstance(v, str) else json.dumps(v))
            a = ['-Config', cp]
            for k, v in (('-SimHeaders', self.fixture), ('-SimLoad', self.load)):
                if v is not None:
                    p = v
                    if not isinstance(v, str):
                        p = os.path.join(d, k[1:] + '.fixture')
                        json.dump(v, open(p, 'w', encoding='utf-8'))
                    a += [k, p]
            if self.step:
                a += ['-SimStepSec', str(self.step)]
            a += self.args
            env = dict(os.environ, FANCURVE_TEST_BATTERY='1' if self.laptop else '0', FANCURVE_SIM_START=START)
            cmd = ([exe] if side == 'new' else ['powershell.exe', '-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', script]) + a
            so = open(os.path.join(d, 'stdout.txt'), 'wb')
            procs.append((side, d, subprocess.Popen(cmd, stdout=so, stderr=subprocess.STDOUT, stdin=subprocess.DEVNULL, env=env, creationflags=0x08000000), so))
        for side, d, p, so in procs:
            if p:
                rc = p.wait()
                so.close()
                open(os.path.join(d, 'exit.txt'), 'w').write(str(rc))
            else:
                rc = int(open(os.path.join(d, 'exit.txt')).read())
            lines = []
            lp = os.path.join(d, 'fan-curve.log')
            for f in (lp + '.1', lp):
                if os.path.exists(f):
                    for x in open(f, encoding='utf-8', errors='replace').read().splitlines():
                        # PowerShell's JSON errors quote the file, line ends included
                        if lines and not re.match(r'\d{4}-\d\d-\d\d \d\d:\d\d:\d\d ', x):
                            lines[-1] += ' ' + x
                        else:
                            lines.append(x)
            js = {}
            for f in FILES:
                q = os.path.join(d, f)
                if os.path.exists(q):
                    t = open(q, encoding='utf-8-sig').read()
                    try:
                        js[f] = json.loads(t)
                    except ValueError:
                        js[f] = t
            csvs = [open(os.path.join(d, f), encoding='utf-8').read() for f in ('thermal-log.csv.1', 'thermal-log.csv') if os.path.exists(os.path.join(d, f))]
            out[side] = (rc, [norm(x, d) for x in lines], js, csvs, open(os.path.join(d, 'stdout.txt'), encoding='utf-8', errors='replace').read())
        diffs = []
        (rc1, l1, j1, c1, _), (rc2, l2, j2, c2, _) = out['old'], out['new']
        if rc1 != rc2:
            diffs.append('exit code old %s new %s: %s | %s' % (rc1, rc2, out['old'][4][-300:], out['new'][4][-300:]))
        l2 = self.explain(l2)
        if l1 != l2:
            n = sum(1 for a, b in zip(l1, l2) if a != b) + abs(len(l1) - len(l2))
            i = next((i for i, (a, b) in enumerate(zip(l1, l2)) if a != b), min(len(l1), len(l2)))
            diffs.append('%d log line(s) differ (old %d, new %d), first at %d:\n      old %s\n      new %s' % (n, len(l1), len(l2), i + 1, (l1 + ['<end>'])[min(i, len(l1))][:700], (l2 + ['<end>'])[min(i, len(l2))][:700]))
        for f in sorted(set(j1) | set(j2)):
            if f not in j1 or f not in j2:
                diffs.append('%s only written by the %s' % (f, 'script' if f in j1 else 'Rust program'))
            elif not near(j1[f], j2[f], f):
                diffs.append('%s differs %s' % (f, where(j1[f], j2[f])))
        if c1 != c2:
            diffs.append('thermal-log.csv differs')
        polls = sum(1 for x in l1 if ' cpu=' in x[:26] or 'cpu=' in x[20:26])
        if not diffs and not keep:
            shutil.rmtree(os.path.dirname(procs[0][1]), ignore_errors=True)
        return self.name, diffs, len(l1), polls

    @staticmethod
    def explain(lines):
        o = []
        for i, x in enumerate(lines):
            if re.search(EXPLAINED[0][0], x):
                if o and re.search(r' mock: set .* 100%$', o[-1]):
                    o.pop()
                continue
            o.append(x)
        return o


CURVE = [[50, 2600], [60, 3000], [68, 3500], [74, 4000], [80, 4600], [86, 5000]]


def hdr(n, role, **k):
    return dict({'match': n, 'role': role, 'enabled': True}, **k)


def walk(seed, n, spikes=True, nulls=False, lo=35, hi=95):
    r = random.Random(seed)
    c, g, rows = r.uniform(45, 70), r.uniform(40, 65), []
    tc, tg = c, g
    for i in range(n):
        if r.random() < 0.02:
            tc = r.uniform(lo, hi)
        if r.random() < 0.02:
            tg = r.uniform(lo, hi - 5)
        c += (tc - c) * 0.08 + r.gauss(0, 0.7)
        g += (tg - g) * 0.08 + r.gauss(0, 0.4)
        a, b = c, g
        if spikes and r.random() < 0.03:
            a += r.uniform(5, 25)
        row = {'cpu': round(a * 8) / 8, 'gpu': round(b, 3), 'board': round(38 + (g - 50) * 0.2, 1)}
        if nulls:
            u = r.random()
            if u < 0.03:
                row['cpu'] = None
            elif u < 0.05:
                row['cpu'] = row['gpu'] = None
        rows.append(row)
    return rows


def headers_fixture(rows, seed=1, **k):
    r = random.Random(seed)
    n = len(rows)
    f = {'headers': [
        {'name': 'CPU Optional Fan', 'rpm': [round(r.uniform(900, 1300)) for _ in range(min(n, 400))]},
        {'name': 'System Fan #1', 'rpm': [round(r.uniform(700, 1200)) for _ in range(min(n, 400))]},
        {'name': 'System Fan #4 / Pump', 'rpm': [3100]},
        {'name': 'System Fan #2', 'rpm': [0]}], 'temps': rows}
    f.update(k)
    return f


def cases(day):
    fx = os.path.join(ROOT, 'tests', 'fixtures')
    ex = json.load(open(os.path.join(ROOT, 'fan-curve.example.json'), encoding='utf-8-sig'))
    v = []
    # every fixture of the script's own tests: with no config, the example config, and as a laptop
    for f in sorted(os.listdir(fx)):
        p = os.path.join(fx, f)
        if 'temps' not in json.load(open(p, encoding='utf-8-sig')):
            continue
        v.append(Case('fixture %s no config' % f, None, p))
        v.append(Case('fixture %s example' % f, ex, p))
        v.append(Case('fixture %s laptop' % f, ex, p, laptop=True))
        v.append(Case('fixture %s smart' % f, dict(ex, profile='Cool', thermalLogEverySec=3, headers=[hdr('Fan X', 'case'), hdr('CPU Optional Fan', 'radiator', minPct=30, curve=[[40, 30], [70, 50], [90, 100]]),
                 hdr('System Fan #4 / Pump', 'pump', pumpFixedPct=70)]), p))
    own = [hdr('CPU Optional Fan', 'radiator', source=['cpu'], curve=[[40, 30], [60, 45], [75, 70], [85, 100]], minPct=25, maxPct=100, hysteresisC=3, emaAlpha=0.3, stepDownPct=2),
           hdr('System Fan #1', 'case', source=['gpu', 'board'], curve=[[35, 30], [55, 45], [70, 80], [78, 100]], minPct=25, maxPct=95, hysteresisC=4, emaAlpha=0.5, stepDownPct=3.5),
           hdr('System Fan #4 / Pump', 'pump', pumpFixedPct=80), hdr('System Fan #2', 'empty', enabled=False)]
    desk = dict(ex, headers=own, thermalLogEverySec=10, hardCeilingC=90)
    # long random runs per header and on the single curve, with and without lost readings
    for s in range(6):
        rows = walk(s, 1500, nulls=s % 2 == 1)
        load = [{'processes': ['explorer'] + (['cs2'] if 300 < i < 420 else []), 'gpuLoad': 95 if 700 < i < 760 else 20} for i in range(len(rows))]
        ctl = [{'poll': 100, 'json': {'pin': None, 'pins': {'CPU Optional Fan': 60}}}, {'poll': 160, 'json': {'pin': 'Quiet', 'pins': {}}}, {'poll': 500, 'json': {'pin': None}}, {'poll': 900, 'json': {'pin': 'nope', 'learning': False}},
               {'poll': 1000, 'json': {'pin': 'Cool', 'pinRpm': 3200}}, {'poll': 1050, 'remove': True}, {'poll': 1300, 'json': {'resetLearnAt': 'r%d' % s}}]
        fixture = headers_fixture(rows, s, load=load, control=ctl, cpuPowerW=62.5, cpuMHz=4100.4, cpuMaxMHz=5050)
        v.append(Case('walk %d headers' % s, desk, fixture, step=[3, 3, 5, 10, 1, 15][s]))
        v.append(Case('walk %d single' % s, dict(ex, thermalLogEverySec=5), dict(fixture), laptop=True, load={'load': load, 'control': ctl}, args=['-SimAmbientC', str(12 + 6 * s)]))
        v.append(Case('walk %d target mode' % s, dict(ex, mode='target', cpuTargetC=70, gpuTargetC=66, roomTempC=30, rampDownStep=200, boostHoldSec=30, profile='Quiet' if s % 2 else 'Game', riseC=1), {'headers': [], 'temps': rows}, laptop=True, args=['-SimAmbientC', '29.5']))
    # learning and cooling health over simulated days at a steady load, from what earlier runs left
    for s in range(2):
        rows = []
        r = random.Random(50 + s)
        for i in range(2400):
            t = 66 + 5 * ((i // 300) % 3) + (0 if i < 1500 else 9 * s) + r.gauss(0, 0.15)
            rows.append({'cpu': round(t, 2), 'gpu': round(t - 10, 2), 'board': 40})
        h = dict(desk, health={'baselineHours': 1, 'baselineMinutes': 10, 'persistHours': 0.5, 'clearHours': 0.25, 'fanDropPct': 8}, thermalLogEverySec=30)
        f = headers_fixture(rows, cpuPowerW=75)
        for q in f['headers'][:2]:
            q['rpm'] = [1200] * 1500 + [1200 - 150 * s] * 900
        v.append(Case('health %d' % s, h, f, step=20))
        v.append(Case('health %d single' % s, dict(ex, health=h['health'], cpuSource='lhm'), f, step=20, laptop=True))
    learned = {'version': 1, 'resetAt': '', 'trims': {'Balanced': {'CPU Optional Fan': -9, 'System Fan #1': 14, 'fan': -7}, 'Quiet': {'fan': 3}}, 'sens': {'System Fan #1': {'20|50': [66.2, 9], '20|60': [66.0, 8]}},
               'tau': {'System Fan #1': 45, 'fan': 1751}, 'floors': {'Balanced': {'CPU Optional Fan': -9, 'System Fan #1': -3}}, 'targets': {'Balanced': {'CPU Optional Fan': {'cpu': 70}}}}
    for s in range(3):
        v.append(Case('learned %d' % s, dict(desk, profiles={'Balanced': {'cpuTargetC': [80, 60, 75][s], 'gpuTargetC': 70, 'learnUpPct': 12, 'learnDownPct': 20}}), headers_fixture(walk(80 + s, 900, spikes=False, lo=60, hi=80)), files={'fan-learn.json': learned}))
        v.append(Case('learned %d single' % s, dict(ex, profiles={'Balanced': {'cpuTargetC': [80, 60, 75][s], 'learnDownPct': 30, 'laptop': {'shiftC': 2, 'curve': [[40, 2500], [70, 3500], [90, 5000]]}}}), {'headers': [], 'temps': walk(80 + s, 900, spikes=False, lo=60, hi=80)}, laptop=True, files={'fan-learn.json': learned}))
    # far over a target, with a table that says more fan makes it hotter and a profile that takes a lot off; then cool again
    bad = dict(learned, trims={}, floors={}, targets={}, sens={k: {'60|70': [74.4, 200], '60|80': [76.9, 41], '60|90': [79.0, 30], '60|100': [81.0, 30], '80|70': [75.1, 26], '80|80': [79.4, 31]} for k in ('CPU Optional Fan', 'System Fan #1', 'fan')}, tau={'CPU Optional Fan': 120, 'System Fan #1': 20, 'fan': 120})
    hot = [{'cpu': 81.4 + (i % 3 - 1) * 0.8 if 40 <= i < 90 or 130 <= i < 170 and i % 20 < 10 else 74.2 if 300 <= i < 420 else 62.0, 'gpu': 45, 'board': 41} for i in range(520)]
    for s, (up, off, most) in enumerate(((20, -30, 100), (10, -30, 100), (10, -10, 75))):
        far = {'cpuTargetC': 70, 'learnUpPct': up, 'learnDownPct': 35, 'radiator': {'offsetPct': off}, 'case': {'offsetPct': off, 'maxPct': most}}
        for step in (3, 10):
            v.append(Case('hot %d every %d s' % (s, step), dict(desk, intervalSec=step, profiles={'Balanced': far}), headers_fixture(hot, cpuPowerW=78), step=step, files={'fan-learn.json': bad}))
        v.append(Case('hot %d single' % s, dict(ex, profiles={'Balanced': {'cpuTargetC': 70, 'learnUpPct': up, 'learnDownPct': 35, 'laptop': {'offsetRpm': off * 25, 'maxRpm': 5000 if most == 100 else 4100}}}), {'headers': [], 'temps': hot, 'cpuPowerW': 78}, laptop=True, files={'fan-learn.json': bad}))
    # the extra speed ends with learning off, a pin or a profile, and does not come back with it; slow polls; bursts
    calm = dict(ex, minRpm=2200, maxRpm=5000, avgSamples=10, rampDownEverySec=6, boostEnabled=False, curve=[[45, 2200], [55, 2900], [62, 3300], [70, 3900], [76, 4600], [82, 5000]], profiles={'Balanced': {'cpuTargetC': 70, 'learnUpPct': 10, 'learnDownPct': 25, 'laptop': {'offsetRpm': -800}}})
    far = dict(desk, profiles={'Balanced': {'cpuTargetC': 70, 'learnUpPct': 20, 'learnDownPct': 35, 'radiator': {'offsetPct': -30}, 'case': {'offsetPct': -30}}})
    once = [66.0] * 40 + [79.0] * 40 + [62.0] * 120
    both = lambda t: [{'cpu': x, 'gpu': 45, 'board': 41} for x in t]
    for what, off, on in (('learning', {'learning': False}, {'learning': True}), ('pin', {'pinRpm': 3000, 'pins': {'CPU Optional Fan': 50}}, {'pinRpm': None, 'pins': {}})):
        c = [{'poll': 80, 'json': off}, {'poll': 120, 'json': on}]
        v.append(Case('extra speed, %s off and on' % what, far, headers_fixture(both(once), cpuPowerW=78, control=c)))
        v.append(Case('extra speed, %s off and on, single' % what, calm, load={'load': [], 'control': c}, args=['-SimTemps', ','.join('%s:45' % x for x in once)], laptop=True))
    r = random.Random(3)
    burst = [66.0] * 20 + [81.4] * 60 + ([65.0] * 22 + [78.0] * 3) * 12 + [round(75 + r.uniform(-2.5, 2.5), 1) for _ in range(150)] + [62.0] * 60 + [79.0] * 20
    v.append(Case('bursts', far, headers_fixture(both(burst), cpuPowerW=78)))
    v.append(Case('bursts single', calm, {'headers': [], 'temps': both(burst), 'cpuPowerW': 40}, laptop=True))
    for step in (40, 90):
        v.append(Case('hot every %d s' % step, dict(far, intervalSec=step), headers_fixture(both([66.0] * 8 + [81.4] * 15 + [62.0] * 20), cpuPowerW=78), step=step))
    # hand edits: broken files, odd values, another program's leftovers
    rows = walk(7, 60)
    f = headers_fixture(rows)
    v.append(Case('bad learn and health files', desk, f, files={'fan-learn.json': '{"trims": ', 'fan-health.json': '[]x', 'fan-control.json': '{bad'}))
    v.append(Case('bad hardware.json', desk, f, files={'hardware.json': '{"headers": ['}))
    v.append(Case('pump on record', desk, f, files={'hardware.json': {'headers': [{'name': 'System Fan #1', 'role': 'pump'}]}}))
    v.append(Case('lhmControls', dict(desk, lhmControls=['cpu optional fan']), f))
    v.append(Case('odd profiles', dict(desk, profile='mine', profiles={' Mine ': {'radiator': {'shiftC': 99, 'minPct': 0, 'curve': [[1, 2]]}, 'learn': 'no', 'cpuTargetC': '80'}, 'cool': {'case': {'curve': [[30, 20], [60, 90]]}, 'pump': {'fixedPct': 85}}, 'x': 3},
             autoProfile={'enabled': True, 'everySec': 2, 'holdSec': 9, 'loadSec': 6, 'rules': [{'profile': 'cool', 'processes': ['MyGame[x64', 'a?c*.exe', ''], 'gpuLoadPct': 50}, {'profile': 'zz'}]}, hardCeilingC=300, thermalLogEverySec=1),
             dict(f, load=[{'processes': ['abc1'] if 10 < i < 15 else ['MyGame[x64'] if 30 < i < 33 else [], 'gpuLoad': 60 if i > 45 else 0} for i in range(60)])))
    v.append(Case('odd numbers', dict(ex, intervalSec='5', hysteresisC=2.50, minRpm=1234, maxRpm='4800', riseC='x', boostEnabled='no', rampDownEnabled=1, ambientBaseC='20', roomTempC=55, outdoorNudge=0, avgSamples=1, hysteresisHoldSec=0), {'headers': [], 'temps': rows}, laptop=True))
    v.append(Case('ramp and boost off', dict(ex, boostEnabled=False, rampDownEnabled=False, ambientEnabled=False), {'headers': [], 'temps': rows}, laptop=True))
    v.append(Case('backend none', dict(ex, backend='none'), f))
    v.append(Case('backend unknown', dict(ex, backend='abc', location={'name': 'X', 'latitude': 999, 'longitude': 1}), f))
    v.append(Case('no temps at all', desk, headers_fixture([{'cpu': None, 'gpu': None}] * 12)))
    v.append(Case('sensor loss', ex, {'headers': [], 'temps': [{'cpu': 70, 'gpu': 60}] * 4 + [{'cpu': None, 'gpu': 60}] * 4 + [{'cpu': None, 'gpu': None}] * 5 + [{'cpu': 60, 'gpu': 50}] * 12}, laptop=True))
    v.append(Case('perHeader on a laptop', dict(desk, perHeader=True), f, laptop=True))
    v.append(Case('razer keys', dict(desk, pid=1234), f))
    edits = [{'poll': 5, 'headers': own[:1]}, {'poll': 9, 'pumpRpmMin': 1100, 'headers': own}, {'poll': 15, 'text': '{"headers": [}'}, {'poll': 20, 'headers': [dict(own[0], curve=[[50, 90], [60, 20]]), hdr('System Fan #1', 'pump')]},
             {'poll': 30, 'headers': own, 'profiles': {'Balanced': {'cpuTargetC': 60}}, 'fanRpmMax': 500}]
    v.append(Case('config edits', desk, dict(headers_fixture(walk(9, 60)), edits=edits, stopAtPoll=50)))
    v.append(Case('calibrate', ex, None, args=['-Calibrate', '-SimTemps', '60,64,70,75,80'], laptop=True))
    v.append(Case('calibrate abort', ex, None, args=['-Calibrate', '-SimTemps', '60,-,-,-,80'], laptop=True))
    v.append(Case('calibrate hot', ex, None, args=['-Calibrate', '-SimTemps', '60,93,70'], laptop=True))
    if day:
        rec = [r for r in csv.DictReader(open(day, encoding='utf-8')) if r['cpu'] or r['gpu']]
        byday = {}
        for r in rec:
            byday.setdefault(r['time'][:10], []).append(r)
        d = max(byday, key=lambda k: len(byday[k]))
        rows, load = [], []
        rs = byday[d]
        num = lambda x: float(x) if x else None
        for a, b in zip(rs, rs[1:]):
            n = max(1, min(40, round((time.mktime(time.strptime(b['time'], '%Y-%m-%d %H:%M:%S')) - time.mktime(time.strptime(a['time'], '%Y-%m-%d %H:%M:%S'))) / 3)))
            for i in range(n):
                mix = lambda k: None if num(a[k]) is None else num(a[k]) if num(b[k]) is None else round((num(a[k]) + (num(b[k]) - num(a[k])) * i / n) * 8) / 8
                rows.append({'cpu': mix('cpu'), 'gpu': mix('gpu'), 'board': 41})
                load.append({'processes': [], 'gpuLoad': num(a['gpuLoad']) or 0})
        print('recorded day: %d rows, %d polls of 3 s (%.1f h)' % (len(rs), len(rows), len(rows) / 1200))
        # in quarters side by side (the script needs hours for a day in one go); each starts 20 minutes early, so what
        # one ends with is built up again in the next
        for q in range(4):
            i, j = max(0, len(rows) * q // 4 - 400), len(rows) * (q + 1) // 4
            v += [Case('day per header %d of 4' % (q + 1), desk, headers_fixture(rows[i:j], load=load[i:j], cpuPowerW=60)),
                  Case('day single curve %d of 4' % (q + 1), ex, {'headers': [], 'temps': rows[i:j]}, load={'load': load[i:j]}, laptop=True)]
    return v


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument('--exe', required=True)
    ap.add_argument('--only', default='')
    ap.add_argument('--day')
    ap.add_argument('--strict', action='store_true', help='cases with a lost reading have to be equal too')
    ap.add_argument('--script', default=os.path.join(ROOT, 'fan-curve.ps1'), help='the script to compare with')
    ap.add_argument('--jobs', type=int, default=4)
    ap.add_argument('--work')
    ap.add_argument('--keep', action='store_true')
    ap.add_argument('--reuse', action='store_true', help='with --work and --keep before: the old outputs there are used again')
    a = ap.parse_args()
    work = a.work or tempfile.mkdtemp(prefix='fancurve-cmp-')
    os.makedirs(work, exist_ok=True)
    src = open(a.script, encoding='utf-8-sig').read()
    line = '$script:simNow = Get-Date'
    assert src.count(line) == 1
    script = os.path.join(work, 'fan-curve.ps1')
    open(script, 'w', encoding='utf-8-sig', newline='').write(src.replace(line, "$script:simNow = [datetime]'%s'" % START))
    todo = [c for c in cases(a.day) if re.search(a.only, c.name)]
    bad = lines = polls = meant = 0
    lossy = {c.name for c in todo if c.loses()}
    with cf.ThreadPoolExecutor(a.jobs) as ex:
        for n, d, l, p in ex.map(lambda c: c.run(work, script, os.path.abspath(a.exe), a.keep or a.reuse, a.reuse), todo):
            lines += l
            polls += p
            if d:
                ok = not a.strict and n in lossy
                meant += ok
                bad += not ok
                print(('INTENDED (a lost reading) %s' if ok else 'DIFF %s') % n)
                for x in d:
                    print('   ' + x)
    print('%d case(s), %d differ%s; %d decision lines and %d log lines compared' % (len(todo), bad, ' and %d differ as intended (a lost reading)' % meant if meant else '', polls, lines))
    if not a.work and not bad:
        shutil.rmtree(work, ignore_errors=True)
    return 1 if bad or not todo else 0


if __name__ == '__main__':
    sys.exit(main())
