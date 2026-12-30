"""Well over the target the fans go up, whatever was learned and whatever the profile takes off; then they come down calmly.

  py -3 tests/rust_hot.py --exe <fan-curve.exe> [--day <thermal-log.csv> --from <time> --to <time>] [--show]      exit 0 = all pass

A PC on 2026-12-30: CPU 81 C, target 70, a profile with offsetPct -30 and learnUpPct 20, both fans held at 70%, because a
table of steady temps from different days said that more fan makes it hotter. --day prints what the program does with a
recorded thermal log. Simulated clock, temps and fans: no hardware, no window.
"""
import argparse, csv, json, os, random, re, shutil, subprocess, sys, tempfile, time

RAD, CASE = 'CPU Optional Fan', 'System Fan #1'
HEADERS = [{'match': CASE, 'role': 'case', 'enabled': True, 'source': ['cpu', 'board'], 'curve': [[30, 45], [40, 55], [50, 70], [60, 88], [68, 100]], 'minPct': 45, 'maxPct': 100, 'hysteresisC': 3, 'emaAlpha': 0.3, 'stepDownPct': 2},
           {'match': RAD, 'role': 'radiator', 'enabled': True, 'source': ['cpu'], 'curve': [[20, 30], [35, 45], [45, 58], [55, 75], [64, 92], [70, 100]], 'minPct': 30, 'maxPct': 100, 'hysteresisC': 3, 'emaAlpha': 0.3, 'stepDownPct': 2}]
PROF = {'cpuTargetC': 70, 'gpuTargetC': 78, 'boardTargetC': 55, 'learnUpPct': 20, 'learnDownPct': 35, 'radiator': {'offsetPct': -30}, 'case': {'offsetPct': -30}}
# steady temps that were read under different heat: 10% more fan "buys" -2.5 and -4.3 C
BAD = {'60|70': [74.46, 206], '60|80': [76.92, 41], '60|90': [79.0, 30], '60|100': [81.0, 30], '80|70': [75.13, 26], '80|80': [79.46, 31]}


def run(exe, temps, prof=None, learn=None, control=None, watts=78, lap=None, step=3, board=40, profs=None):
    """one dict: pct per fan and poll (or rpm), log, status, auto, learn"""
    d = tempfile.mkdtemp(prefix='fancurve-hot-')
    try:
        c = {'ambientEnabled': False, 'autoProfile': {'enabled': False}, 'profile': 'Balanced', 'profiles': dict(profs or {}, Balanced=dict(PROF, **(prof or {}))), 'headers': HEADERS}
        json.dump(dict(c, **(lap or {})), open(os.path.join(d, 'fan-curve.json'), 'w'))
        json.dump(dict({'version': 1, 'resetAt': '', 'trims': {}, 'floors': {}, 'sens': {}, 'tau': {RAD: 120, CASE: 120, 'fan': 120}, 'targets': {}, 'spikes': True}, **(learn or {})), open(os.path.join(d, 'fan-learn.json'), 'w'))
        fx = {'load': [], 'control': control or [], 'cpuPowerW': watts}
        a = [exe, '-Config', os.path.join(d, 'fan-curve.json'), '-SimStepSec', str(step)]
        if lap is None:
            fx.update(headers=[{'name': CASE, 'rpm': [1250]}, {'name': RAD, 'rpm': [1220]}], temps=[{'cpu': t, 'gpu': 45, 'board': board} for t in temps])
            a.append('-SimHeaders')
        else:
            a += ['-SimTemps', ','.join('%s:-' % t for t in temps), '-SimLoad']
        json.dump(fx, open(os.path.join(d, 'fx.json'), 'w'))
        env = dict(os.environ, FANCURVE_FAKE_HW=d, FANCURVE_NO_HW='1', FANCURVE_TEST_BATTERY='0', FANCURVE_SIM_START='2026-01-05T08:00:00')
        out = subprocess.run(a + [os.path.join(d, 'fx.json')], env=env, capture_output=True, text=True, creationflags=0x08000000, timeout=600).stdout
        rd = lambda n: json.load(open(os.path.join(d, n), encoding='utf-8-sig')) if os.path.exists(os.path.join(d, n)) else {}
        n, r = len(temps), {'log': out, 'learn': rd('fan-learn.json')}
        auto = rd('fan-auto.json')
        r['why'] = {f['name']: f['learnWhy'] for f in auto.get('fans', []) if 'learnWhy' in f}
        if lap is not None:
            r['fan'] = [int(x or y) for x, y in re.findall(r' cpu=\S* gpu=\S* (?:avg=\S+ )?(?:-> (\d+) rpm|target=(\d+) )', out)]
            assert len(r['fan']) == n, out[-2000:]
            return r
        for f in (RAD, CASE):
            r[f] = [0] * n
        for day, h, m, s, f, p in re.findall(r'(?m)^\S+-(\d\d) (\d\d):(\d\d):(\d\d) mock: set (CPU Optional Fan|System Fan #1) (\d+)%', out):
            k = ((int(day) - 5) * 86400 + int(h) * 3600 + int(m) * 60 + int(s) - 28800) // step
            r[f][k:] = [int(p)] * (n - k)
        assert all(r[RAD]) and all(r[CASE]), out[-2000:]
        return r
    finally:
        shutil.rmtree(d, ignore_errors=True)


def first(v, f):
    return next((i for i, x in enumerate(v) if f(x)), 10 ** 6)


def turns(v):
    """how often a speed changes its direction"""
    d = [b - a for a, b in zip(v, v[1:]) if b != a]
    return sum(1 for a, b in zip(d, d[1:]) if a * b < 0)


def closed(exe, watts, n, room=33.0):
    """temps that follow the fan: a cooler with 90 s, a chip with 4 s; `watts(i)` per poll. One run per 5 polls, each from the start"""
    amb, tc, td, temps, pct = room, None, None, [], 70
    r = None
    while len(temps) < n:
        for _ in range(5):
            w = watts(len(temps))
            for _ in range(3):
                x = 1 - pct / 100
                goal = amb + w * (0.10 + 0.9 * x * x)
                tc = goal if tc is None else tc + (goal - tc) / 90
                die = tc + w * 0.42
                td = die if td is None else td + (die - td) / 4
            temps.append(round(td, 1))
        r = run(exe, temps)
        pct = r[RAD][-1]
    return temps, r


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument('--exe', required=True)
    ap.add_argument('--day')
    ap.add_argument('--from', dest='a', default='')
    ap.add_argument('--to', dest='b', default='9')
    ap.add_argument('--show', action='store_true')
    a = ap.parse_args()
    exe, bad = os.path.abspath(a.exe), []
    if a.day:
        rec = [r for r in csv.DictReader(open(a.day, encoding='utf-8')) if r['cpu'] and a.a <= r['time'] <= a.b]
        sec = [time.mktime(time.strptime(r['time'], '%Y-%m-%d %H:%M:%S')) for r in rec]
        temps, at = [], []
        for i in range(len(rec) - 1):
            k = round((sec[i + 1] - sec[i]) / 3)
            at.append(len(temps))
            temps += [round(float(rec[i]['cpu']) + (float(rec[i + 1]['cpu']) - float(rec[i]['cpu'])) * j / k, 1) for j in range(k)]
        r = run(exe, temps, learn={'sens': {RAD: BAD, CASE: BAD}}, watts=70)
        print('time      CPU   recorded  now')
        for i, x in enumerate(at):
            print('%s  %s  %s%%  %d%%' % (rec[i]['time'][11:], rec[i]['cpu'], re.search(RAD + r'=(\d+)%', rec[i]['fans']).group(1), r[RAD][x]))
        return 0

    def ok(c, t):
        print(('ok   ' if c else 'FAIL ') + t)
        if not c:
            bad.append(t)

    sec = lambda i: i * 3 if i < 10 ** 6 else 'never'
    warm = [66.0] * 40
    both = (RAD, CASE)

    # 81.4 C with the table that says more fan makes it hotter; not still enough to correct the table
    held = [81.4 + (0.8 if i % 2 else -0.8) for i in range(60)]
    r = run(exe, warm + held, learn={'sens': {RAD: BAD, CASE: BAD}})
    ok(not re.search(r'buys|least noise', ' '.join(r['why'].values())), 'no hold for noise: %s' % r['why'][RAD])
    for f in both:
        t = first(r[f][40:], lambda p: p == 100)
        ok(t * 3 <= 60, '11 C over with a polluted table: %s at 100%% %s s after the heat (highest %d%%)' % (f, sec(t), max(r[f])))
        ok(r['why'][f] == 'at full speed, still 11 C over: more fan cannot cool it further', 'the text at the top speed: %s' % r['why'][f])
    r = run(exe, warm + [81.4] * 7)
    ok(re.fullmatch(r'11 C over target: fan up to (7[1-9]|[89]\d)%', r['why'][RAD]) is not None, 'the text on the way up: %s' % r['why'][RAD])
    # the profile's own cap: offset -30 and +20 end at 90%, +0 at 70%
    for up in (20, 0):
        r = run(exe, warm + [81.4] * 60, prof={'learnUpPct': up})
        t = first(r[RAD][40:], lambda p: p == 100)
        ok(t * 3 <= 60, 'offset -30, learnUpPct %d: 100%% %s s after the heat (highest %d%%)' % (up, sec(t), max(r[RAD])))
        ok(all(abs(x) <= up for x in (r['learn'].get('trims', {}).get('Balanced') or {'x': 0}).values()), 'what is saved stays inside learnUpPct %d: %s' % (up, r['learn'].get('trims')))
    for step in (1, 10, 15, 30, 40, 60, 90):
        r = run(exe, [66.0] * 10 + [81.4] * max(8, 240 // step), step=step)
        t = first(r[RAD][10:], lambda p: p == 100)
        ok(t * step <= max(60, 4 * step), 'a reading every %d s: 100%% %s s after the heat' % (step, t * step if t < 10 ** 6 else 'never'))
    # 3.5 C over, steady: never held
    r = run(exe, [73.5] * 400, learn={'sens': {RAD: BAD, CASE: BAD}})
    ok(r[RAD][-1] == 100 and r[RAD][60] > r[RAD][0], '3.5 C over for 20 min: %d%% after 3 min, %d%% at the end' % (r[RAD][60], r[RAD][-1]))
    # what holds: the profile's maxPct, a pin, learning off
    r = run(exe, warm + [81.4] * 60, prof={'radiator': {'offsetPct': -30, 'maxPct': 60}})
    ok(max(r[RAD][5:]) == 60 and r['why'][RAD] == 'at the highest speed set for this fan (60%), still 11 C over', 'maxPct 60: %d%%, %s' % (max(r[RAD][5:]), r['why'][RAD]))
    r = run(exe, warm + [81.4] * 60, control=[{'poll': 0, 'json': {'pins': {RAD: 50}}}])
    ok(set(r[RAD]) == {50} and r[CASE][-1] == 100, 'a pin at 50%% holds, the other fan goes up (%s, %d%%)' % (sorted(set(r[RAD])), r[CASE][-1]))
    r = run(exe, warm + [81.4] * 60, control=[{'poll': 0, 'json': {'learning': False}}])
    ok(max(r[RAD]) == 70, 'learning off: the curve and nothing else (%d%%)' % max(r[RAD]))
    r = run(exe, warm + [81.4] * 40 + [68.0] * 60, control=[{'poll': 80, 'json': {'pins': {RAD: 50}}}, {'poll': 100, 'json': {'pins': {}}}])
    ok(r[RAD][79] == 100 and max(r[RAD][102:]) <= 90, 'a pin ends the extra speed: %d%% before, %d%% after it' % (r[RAD][79], max(r[RAD][102:])))
    # another profile, still over its target: no step back; one with a target over the temp: the extra speed ends
    for name, target, least in (('Cool', 68, 100), ('Quiet', 84, 0)):
        r = run(exe, warm + [81.4] * 60, control=[{'poll': 80, 'json': {'pin': name}}], profs={name: dict(PROF, cpuTargetC=target)})
        v = r[RAD]
        ok(v[79] == 100 and (min(v[80:]) >= least if least else v[-1] <= 75), 'to %s with a target of %d C at 81 C: %d%% before, lowest %d%% after it' % (name, target, v[79], min(v[80:])))
    # a board sensor over its target is no reason to go past the limit
    r = run(exe, [60.0] * 300, board=64)
    ok('past' not in r['log'] and 'it lasts' not in r['log'], 'a board sensor 9 C over: only the learned part (%d%%)' % r[CASE][-1])
    # short spikes: the fan does what the curve says
    rnd = random.Random(4)
    for name, n in (('one reading', 1), ('two readings', 2), ('three readings', 3)):
        t = [round(rnd.uniform(63, 67), 1) for _ in range(400)]
        for i in range(40, 390, 25):
            t[i:i + n] = [82.0] * n
        r = run(exe, t)
        ok('it lasts' not in r['log'] and max(r[RAD][3:]) <= 72, 'spikes of %s to 82 C: at most %d%%' % (name, max(r[RAD][3:])))
    # 81 and 68 by the minute, and 81 and 60
    for low in (68.0, 60.0):
        r = run(exe, warm + ([81.0] * 20 + [low] * 20) * 20)
        v = r[RAD][40 + 120:]
        ok(max(v) - min(v) <= 10 and v[0] >= 90, '81 and %d C by the minute for 20 min: the fan stays at %d to %d%%, %d turns' % (low, min(v), max(v), turns(v)))
    # and down: not at once, never fast, and really down
    r = run(exe, warm + [81.4] * 40 + [60.0] * 1000)
    v, base = r[RAD][80:], run(exe, [60.0] * 40, control=[{'poll': 0, 'json': {'learning': False}}])[RAD][-1]
    drop = max(a - b for a, b in zip(v, v[10:]))
    ok(v[25] >= 90 and drop <= 8 and v[360] <= base + 20 and v[960] <= base + 1, 'heat over: %d%% after 75 s, at most %d%% in 30 s, %d%% after 18 min, %d%% after 48 (curve %d%%)' % (v[25], drop, v[360], v[960], base))
    # a real load, then only bursts: 20 s of them are over the target again and again, the minutes around them are not
    for idle, top, every in ((65.0, 78.0, 25), (66.0, 76.0, 20)):
        r = run(exe, warm + [81.4] * 100 + ([idle] * (every - 3) + [top] * 3) * (1200 // every))
        v = r[RAD]
        ok(v[139] == 100 and max(v[740:]) <= 80, '3 min of 81 C, then %d C with 9 s at %d C every %d s: %d%% after 10 min, %d%% after 30, at most %d%% from there on' % (idle, top, every * 3, v[340], v[740], max(v[740:])))
    # heat that comes back finds what was learned: the trim took over what the extra speed had shown to be needed
    r = run(exe, warm + [81.4] * 200 + [62.0] * 200 + [79.0] * 40)
    ok(r[RAD][440] >= 80, 'heat back after 10 min: %d%% at the first reading, %d%% 15 s later' % (r[RAD][440], r[RAD][445]))
    # heat around the 5 C line is one rise, said once
    rnd = random.Random(9)
    r = run(exe, warm + [round(75 + rnd.uniform(-2.5, 2.5), 1) for _ in range(600)])
    said = len(re.findall(RAD + r'.*it lasts', r['log']))
    ok(said == 1, '30 min around 5 C over: "it lasts" is in the log %d times' % said)
    # temps that follow the fan
    temps, r = closed(exe, lambda i: 60 if i < 40 else 80, 400)
    v = r[RAD]
    ok(max(temps[300:]) <= 76 and turns(v[100:]) <= 2, 'closed loop, 80 W: %.1f C at the end, fan %d to %d%% over the last 5 min, %d turns' % (temps[-1], min(v[300:]), max(v[300:]), turns(v[100:])))
    temps, r = closed(exe, lambda i: 80 if i // 20 % 2 else 55, 500)
    v = r[RAD]
    ok(max(v[150:]) - min(v[150:]) <= 10, 'closed loop, 55 and 80 W by the minute: %.1f to %.1f C, fan %d to %d%%, %d turns in 17 min' % (min(temps[150:]), max(temps[150:]), min(v[150:]), max(v[150:]), turns(v[150:])))
    if a.show:
        print([(t, p) for t, p in zip(temps, v)][::5])
    # the one fan of a laptop, with calm settings
    calm = {'headers': [], 'minRpm': 2200, 'maxRpm': 5000, 'avgSamples': 10, 'rampDownEverySec': 6, 'boostEnabled': False, 'curve': [[45, 2200], [55, 2900], [62, 3300], [70, 3900], [76, 4600], [82, 5000]]}
    lp = {'learnUpPct': 10, 'learnDownPct': 25, 'laptop': {'offsetRpm': -800}}
    r = run(exe, warm + [79.0] * 60, prof=lp, lap=calm, watts=40)
    t = first(r['fan'][40:], lambda p: p == 5000)
    ok(t * 3 <= 75, 'laptop, 9 C over: 5000 rpm %s s after the heat (highest %d): %s' % (sec(t), max(r['fan']), r['why']['fan']))
    r = run(exe, warm + [79.0] * 60, prof=dict(lp, laptop={'offsetRpm': -800, 'maxRpm': 4000}), lap=calm, watts=40)
    ok(max(r['fan']) == 4000 and '(4000 rpm), still 9 C over' in r['why']['fan'], 'laptop, maxRpm 4000 holds: %d, %s' % (max(r['fan']), r['why']['fan']))
    t = list(warm)
    for _ in range(6):
        t += [97.0] + [66.0] * 40
    r = run(exe, t, prof=lp, lap=calm, watts=40)
    ok('it lasts' not in r['log'] and max(r['fan']) <= r['fan'][39] + 700, 'laptop, one reading of 97 C every 2 min: at most %d rpm (%d before)' % (max(r['fan']), r['fan'][39]))
    print('%d failed' % len(bad) if bad else 'all pass')
    return 1 if bad else 0


if __name__ == '__main__':
    sys.exit(main())
