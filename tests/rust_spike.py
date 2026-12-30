"""One short spike does not make a laptop loud for long, and heat that lasts is not cooled later than in 2.2.0.

  py -3 tests/rust_spike.py --exe <fan-curve.exe> [--base <fan-curve.exe of 2.2.0>] [--show]      exit 0 = all pass

The patterns are the ones of a Blade 17 on 2026-12-29. One: a steady 35 W, 63 to 68 C, the target 70 C, a trim of -25% that
had held it for minutes, then readings of 76 to 83 C, one or two at a time. Two: one reading of 97 C at a steady 36 W. What 2.2.0 does with the same temperatures is kept in
fixtures/spike-2.2.0.json; with --base it is measured again and written there. Simulated clock and temps, no hardware, no window.
"""
import argparse, concurrent.futures as cf, json, os, random, re, shutil, subprocess, sys, tempfile

TARGET = 70
# the settings that laptop had while it happened, and the calm ones it has now
SETS = {'defaults': {}, 'calm': {'avgSamples': 10, 'rampDownEverySec': 6, 'boostEnabled': False}}
AT = 80  # the poll the heat starts at
KEPT = os.path.join(os.path.dirname(os.path.abspath(__file__)), 'fixtures', 'spike-2.2.0.json')
# 2.2.0 (4bfe3d7): {case: [[poll, rpm], ...]}, a pair at each change of the speed
BASE = {}


def run(exe, temps, watts=None, cfg=None, trim=-25, learn=None, step=3, lines=None):
    d = tempfile.mkdtemp(prefix='fancurve-spike-')
    try:
        prof = {'cpuTargetC': TARGET, 'gpuTargetC': 78, 'learnUpPct': 10, 'learnDownPct': 25, 'laptop': {'curve': [[45, 2200], [55, 2900], [62, 3300], [70, 3900], [76, 4600], [82, 5000]]}}
        c = {'minRpm': 2200, 'maxRpm': 5000, 'ambientEnabled': False, 'autoProfile': {'enabled': False}, 'profiles': {'Balanced': prof}}
        json.dump(dict(c, **(cfg or {})), open(os.path.join(d, 'fan-curve.json'), 'w'))
        json.dump(learn or {'version': 1, 'resetAt': '', 'trims': {'Balanced': {'fan': trim}}, 'floors': {}, 'sens': {}, 'tau': {}, 'targets': {'Balanced': {'fan': {'cpu': TARGET}}}}, open(os.path.join(d, 'fan-learn.json'), 'w'))
        json.dump(dict({'load': [], 'control': []}, **({'cpuPowerW': watts} if watts else {})), open(os.path.join(d, 'fx.json'), 'w'))
        env = dict(os.environ, FANCURVE_FAKE_HW=d, FANCURVE_NO_HW='1', FANCURVE_TEST_BATTERY='0', FANCURVE_SIM_START='2026-01-05T08:00:00')
        a = [exe, '-Config', os.path.join(d, 'fan-curve.json'), '-SimStepSec', str(step), '-SimTemps', ','.join(t if isinstance(t, str) else '%s:-' % t for t in temps), '-SimLoad', os.path.join(d, 'fx.json')]
        out = subprocess.run(a, env=env, capture_output=True, text=True, creationflags=0x08000000, timeout=600).stdout
        rpm = [int(x or y) for x, y in re.findall(r' cpu=\S* gpu=\S* (?:avg=\S+ )?(?:-> (\d+) rpm|target=(\d+) )', out)]
        assert len(rpm) == len(temps), out[-2000:]
        if lines is not None:
            lines.append([x for x in out.splitlines() if ' cpu=' in x[:26]])
        return rpm, [x[11:] for x in out.splitlines() if ' learn: ' in x or '(short spike)' in x], json.load(open(os.path.join(d, 'fan-learn.json'), encoding='utf-8-sig'))
    finally:
        shutil.rmtree(d, ignore_errors=True)


def steady(n, seed=5, lo=63.0, hi=68.0):
    r = random.Random(seed)
    return [round(r.uniform(lo, hi), 1) for _ in range(n)]


def spiked(n=480):
    """two readings, two under, one, one under, two: the mean of 20 s goes 3 C and more over the target"""
    t = steady(n)
    for i, v in ((0, 83), (1, 82), (3, 81), (5, 83), (6, 76)):
        t[AT + i] = v
    return t


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument('--exe', required=True)
    ap.add_argument('--base')
    ap.add_argument('--only', default='', choices=['', 'before', 'unread'], help='only the table of what stands before a spike, or the one of lost readings')
    ap.add_argument('--days', type=int, default=150, help='random days with lost readings')
    ap.add_argument('--show', action='store_true')
    a = ap.parse_args()
    exe, bad = os.path.abspath(a.exe), []
    if os.path.exists(KEPT) and (a.only or not a.base):
        BASE.update(json.load(open(KEPT)))

    def ok(c, t):
        print(('ok   ' if c else 'FAIL ') + t)
        if not c:
            bad.append(t)

    def base(name, *args, **k):
        """what 2.2.0 did: its speeds, as (poll, speed) at each change"""
        if a.base:
            r = run(os.path.abspath(a.base), *args, **k)[0]
            BASE[name] = [[i, x] for i, x in enumerate(r) if not i or r[i - 1] != x]
        r = []
        for (i, x), j in zip(BASE[name], [q[0] for q in BASE[name][1:]] + [len(args[0])]):
            r += [x] * (j - i)
        return r

    # What stands before a spike: idle moments, watts that are not read for a while, a start just before. The spike is one of a
    # load that is usual here in all of them, so soon after it the fan is as if there had been none. And before a rise: never
    # later than 2.2.0
    def before(n, dips, low, warm):
        """n polls of 35 W, 63 to 68 C; dips = [(polls before the end, how many)] at `low` W and `warm` C"""
        r = random.Random(3)
        t, w = [round(r.uniform(63, 68), 1) for _ in range(n)], [35] * n
        for a, k in dips:
            for i in range(n - a, n - a + k):
                t[i], w[i] = (round(r.uniform(warm, warm + 2), 1) if warm else t[i]), low
        return t, w

    table = {'nothing': (110, [], 22, 0), '30 s idle 2.5 min before': (110, [(60, 10)], 22, 0), 'the same, and cooler': (110, [(60, 10)], 22, 54),
             '45 s idle and cool, up to 15 s before': (110, [(20, 15)], 22, 54), '90 s idle and cool, up to 30 s before': (110, [(40, 30)], 12, 54),
             'idle and cool 15 s of every 45 s': (110, [(k, 5) for k in range(95, 5, -15)], 15, 57), 'watts not read for 1 min': (110, [(40, 20)], None, 0),
             'a start 1 min before': (20, [], 22, 0), '5 min idle, then 2.2 min of work': (150, [(150, 105)], 10, 50)}

    def row(q):
        name, what, trim = q
        cfg, (t0, w0), n = SETS[name], before(*table[what]), table[what][0]
        got = {}
        for kind in ('none', 'some', 'one', 'heat'):
            r = random.Random(9)
            if kind == 'heat':
                t, w = t0 + [round(r.gauss(77, 4), 1) for _ in range(40)], w0 + [55] * 40
            else:
                t, w = t0 + [round(r.uniform(63, 68), 1) for _ in range(230)], w0 + [35] * 230
                for i, v in {'none': (), 'one': ((0, 97),), 'some': ((0, 83), (1, 82), (3, 81), (5, 83), (6, 76))}[kind]:
                    t[n + i] = v
            got[kind] = run(exe, t, w, cfg, trim=trim), kind != 'none' and base('before %s %d %s %s' % (what, trim, kind, name), t, 35, cfg, trim=trim)
        return q, n, got

    if a.only in ('', 'before'):
        with cf.ThreadPoolExecutor(6) as ex:
            for (name, what, trim), n, got in ex.map(row, [(name, what, trim) for name, trim in (('calm', -25), ('defaults', -25), ('calm', 0)) for what in table]):
                none, ((some, log, _), old), ((once, _, _), old1), ((heat, _, _), old2) = got['none'][0][0], got['some'], got['one'], got['heat']
                over = lambda r, i: max(x - y for x, y in zip(r[n + i:], none[n + i:]))
                ok(not any('trim back to 0' in x for x in log) and over(some, 60) <= (200 if trim else 300), 'before it %s, %s, trim %d: 3 min after spikes at most %d rpm over a fan that had none (2.2.0 %d)' % (what, name, trim, over(some, 60), over(old, 60)))
                ok(once[n + 5] <= max(none[n + 5], *once[n - 5:n]) + 100 and sum(once[n:n + 20]) < sum(old1[n:n + 20]), '    97 C once: 15 s later %d rpm (2.2.0 %d, without it %d)' % (once[n + 5], old1[n + 5], none[n + 5]))
                slow = [(i - n, x, y) for i, (x, y) in enumerate(zip(heat, old2)) if i >= n and x < y]
                ok(not slow, '    heat that lasts: at no poll slower than 2.2.0 %s' % slow[:4])
    # One property, many random days: from a lost reading until 3 real readings after it the fan is never slower than with
    # spikeC 0 (by 100 rpm at most: there a spike counts as heat, and leaves some extra speed for a while since 2.3.1), and the hard limit acts in the same poll, always. Spikes, heat that lasts, idle moments and losses of 1 to 5
    # polls of the CPU, the GPU or both, at any place
    def day(seed):
        r = random.Random(seed)
        n = 170
        c, g, w = ([x + r.gauss(0, 1.3) for x in [m] * n] for m in (r.uniform(60, 67), r.uniform(45, 60), 35))
        for _ in range(r.randint(3, 8)):
            i, s = r.randrange(15, n - 8), r.choice((c, c, c, g))
            kind = r.random()
            if kind < 0.6:
                for k in range(r.randint(1, 3)):
                    s[i + k] = r.uniform(74, 97 if r.random() < 0.3 else 84)
            else:
                up, k = (r.uniform(6, 16), r.randint(8, 50)) if kind < 0.8 else (-r.uniform(5, 14), r.randint(5, 40))
                for q in range(i, min(n, i + k)):
                    s[q] += up
                    w[q] += up * r.choice((0, 1.5))
        gone = [set() for _ in range(n)]
        for _ in range(r.randint(2, 6)):
            i, who = r.randrange(12, n - 6), r.choice(('c', 'g', 'cg'))
            for q in range(i, i + r.randint(1, 5)):
                gone[q] |= set(who)
        rows = ['%s:%s' % ('-' if 'c' in x else round(a, 1), '-' if 'g' in x else round(b, 1)) for a, b, x in zip(c, g, gone)]
        cfg = dict(r.choice(list(SETS.values())), **r.choice(({}, {}, {'mode': 'target', 'cpuTargetC': 70, 'gpuTargetC': 66})))
        kw = dict(watts=r.choice((None, [round(x, 1) for x in w])), trim=r.choice((0, -10, -25)))
        lines = []
        new, old = (run(exe, rows, cfg=dict(cfg, **x), lines=lines, **kw)[0] for x in ({}, {'spikeC': 0}))
        hard = [[' ceiling="' in x for x in v] for v in lines]
        near = [any(gone[q] for q in range(max(0, i - 3), i + 1)) for i in range(n)]
        return seed, [(i, a, b) for i, (a, b) in enumerate(zip(new, old)) if near[i] and a < b - 100], hard[0] == hard[1], sum(near), any('(short spike)' in x for x in lines[0])

    if a.only in ('', 'unread'):
        with cf.ThreadPoolExecutor(6) as ex:
            got = list(ex.map(day, range(a.days)))
        bad_days = [g[:2] for g in got if g[1]]
        ok(not bad_days, 'readings lost at any place: %d random days, %d polls near a lost reading, slower than with spikeC 0 on %d days%s' % (len(got), sum(g[3] for g in got), len(bad_days), ''.join('\n       %s %s' % (s, v[:6]) for s, v in bad_days[:8])))
        ok(all(g[2] for g in got), '    the hard limit acts in the same polls on every day')
        ok(sum(g[4] for g in got) > len(got) / 3, '    and a spike was left out on %d of them' % sum(g[4] for g in got))
    for name, cfg in SETS.items() if not a.only else ():
        for w in (None, 35):
            t = spiked()
            old = base('spike ' + name, t, 35, cfg)
            new, log, learn = run(exe, t, w, cfg)
            was = max(new[AT - 20:AT])
            quiet = lambda r: next((i for i in range(AT + 7, len(r) - 20) if max(r[i:i + 20]) <= was + 100), None)
            q, p = quiet(new), quiet(old)
            m = lambda i: 'not in %d min' % ((len(t) - AT) * 3 / 60) if i is None else '%.1f min' % ((i - AT) * 3 / 60)
            ok(old[AT - 20:AT] == new[AT - 20:AT] and any('trim back to 0' in x for x in log) is False, 'spike, %s, %s W: the same fan before it (%d rpm), no trim back to 0' % (name, w, was))
            ok(max(new[AT:]) <= max(old[AT:]) - 400, '    fastest %d rpm, 2.2.0 %d' % (max(new[AT:]), max(old[AT:])))
            ok(q is not None and (q - AT) * 3 <= 300 and (p is None or p > q), '    as quiet as before after %s, 2.2.0 %s' % (m(q), m(p)))
            ok(new[AT + 200] <= was + 100 and all(x <= y for x, y in zip(new, old)), '    10 min later %d rpm, 2.2.0 %d; at no poll faster than 2.2.0' % (new[AT + 200], old[AT + 200]))
            ok(not learn['floors'] and learn['trims']['Balanced']['fan'] <= -22, '    no floor is left, the trim is at %s%%' % learn['trims']['Balanced']['fan'])
            if a.show:
                print('\n'.join('      ' + x for x in log))
        # one reading of 97 C between 72 and 63: the average of 10 goes from 65.4 to 68.7
        for hot in ([97], [82, 80]):
            t = [65.4] * AT + [72 if len(hot) == 1 else 66] + hot + [63, 60, 62, 61] + [62.5] * 120
            old = base('%s once %s' % (hot, name), t, 36, cfg, trim=0)
            for w in (None, 36):
                new, log, _ = run(exe, t, w, cfg, trim=0)
                was, end = max(new[AT - 5:AT + 1]), AT + 1 + len(hot)
                back = lambda r: (next(i for i in range(end, len(r)) if max(r[i:]) <= was) - end) * 3
                ok(new[:end] == old[:end], '%s C once, %s, %s W: as in 2.2.0 while it is there (%d, then %d rpm)' % (hot, name, w, was, max(new[AT:])))
                ok(back(new) <= 6 and back(new) < back(old) and all(x <= y for x, y in zip(new[:end + 20], old)), '    back at %d rpm %d s after it is gone, 2.2.0 %d s; for a minute at no poll faster than 2.2.0' % (was, back(new), back(old)))
                if a.show:
                    print('      new %s' % new[AT:AT + 45], '      old %s' % old[AT:AT + 45], sep='\n')
        # heat that lasts: from the same quiet state; a jump, a slow climb, mild heat, heat that goes up and down
        flat = steady(200)
        lasting = {
            'jump to 80': lambda i: 80, 'jump to 84': lambda i: 84, 'jump to 76': lambda i: 76, 'to 72': lambda i: 72, 'climb': lambda i: min(82, 68 + 0.5 * i),
            'one spike, then 80': lambda i: (97, 66, 64, 65)[i] if i < 4 else 80, 'every other': lambda i: (84, 66)[i % 2], 'two of three': lambda i: (80, 80, 66)[i % 3],
            'spike, then 80': lambda i: (83, 82, 66, 66, 65)[i] if i < 5 else 80,
        }
        for kind, f in lasting.items():
            t = flat[:AT] + [f(i) for i in range(120)]
            old = base('%s %s' % (kind, name), t, 35, cfg)
            for w in (None, 35, [35] * AT + [60] * 120):
                new, log, _ = run(exe, t, w, cfg)
                slow = [(i, x, y) for i, (x, y) in enumerate(zip(new, old)) if x < y]
                if kind in ('every other', 'two of three'):
                    ok(new[-1] >= old[-1] and (not slow or slow[-1][0] <= AT + 14), 'heat with gaps, %s, %s, %s W: slower than 2.2.0 only in polls %s of it' % (kind, name, 'more' if isinstance(w, list) else w, [x[0] - AT for x in slow]))
                elif 'spike' in kind:
                    # the spike first costs less than in 2.2.0, so what counts is when the heat after it has its fan
                    full = lambda r: next(i for i in range(AT + 5, len(r)) if r[i] >= max(old[AT + 5:]))
                    ok(full(new) <= full(old), 'lasting, %s, %s, %s W: full fan %d polls after it began, 2.2.0 %d' % (kind, name, 'more' if isinstance(w, list) else w, full(new) - AT - 5, full(old) - AT - 5))
                else:
                    ok(not slow and max(new) > max(new[:AT]), 'lasting, %s, %s, %s W: at no poll slower than 2.2.0%s' % (kind, name, 'more' if isinstance(w, list) else w, ''.join(' ' + str(x) for x in slow[:5])))
                if a.show and slow:
                    print('\n'.join('      ' + x for x in log))
        # heat that lasts, with the noise a real CPU has: a peak in it is no spike, and a dip does not end it. A load that is
        # higher tells it at once; at the same watts a dip back to where it was before can cost 3 polls
        for mid, sd in ((77, 4), (73, 3), (68, 4)):
            for trim in (0, -25):
                def one(seed):
                    r = random.Random(seed)
                    t = [round(r.uniform(63, 67), 1) for _ in range(AT)] + [round(r.gauss(mid, sd), 1) for _ in range(60)]
                    old = base('noise %d %d %d %s' % (mid, trim, seed, name), t, 35, cfg, trim=trim)
                    more, same = (run(exe, t, w, cfg, trim=trim)[0] for w in ([35] * AT + [55] * 60, None))
                    return [[(i - AT, x, y) for i, (x, y) in enumerate(zip(n, old)) if x < y] for n in (more, same)]
                with cf.ThreadPoolExecutor(8) as ex:
                    got = list(ex.map(one, range(8)))
                ok(not any(g[0] for g in got), 'noisy heat of %d C at a higher load, %s, trim %d: at no poll slower than 2.2.0%s' % (mid, name, trim, ''.join(' ' + str(g[0][:4]) for g in got if g[0])))
                if mid > TARGET:
                    ok(max(len(g[1]) for g in got) <= 3, '    with no load read: slower in at most %d polls of it' % max(len(g[1]) for g in got))
    # heat that never goes under the target and has peaks in it, at the same watts: a row of readings, however low the ones between are
    def peaks(q):
        what, seed, step, may = q
        r = random.Random(seed)
        f = (lambda i: what[i % len(what)]) if isinstance(what, tuple) else (lambda i: round(r.uniform(81, 84.5), 1) if r.random() < 0.3 else max(what + 0.0, round(r.gauss(what + 1.5, 0.6), 1)))
        t = [round(r.uniform(63, 67), 1) for _ in range(AT)] + [f(i) for i in range(80)]
        (new, _, _), (old, _, _) = (run(exe, t, 35, {**SETS['calm'], 'intervalSec': step, **x}, step=step) for x in ({}, {'spikeC': 0}))
        slow = [i - AT for i, (x, y) in enumerate(zip(new, old)) if x < y - 100]
        return '%s, seed %d, every %d s: slower in polls %s' % (what, seed, step, slow) if len(slow) > may else None
    # what may be: a peak every other reading is told a reading later; just 1 C over between peaks after 24 s (every 10 s
    # also twice a reading later: with spikeC 0 each peak speeds the fan up past the trim since 2.3.1)
    todo = [((84, 73, 73), 0, 3, 0), ((90, 74, 74), 0, 3, 0), ((84, 73, 73), 0, 10, 1), ((82, 72.5), 0, 3, 1), ((80, 72), 0, 3, 1), ((83, 71, 71, 71), 0, 3, 3), ((83, 71, 71, 71), 0, 10, 7)] + [(m, s, 3, 1) for m in (71.6, 72, 73) for s in range(24)]
    with cf.ThreadPoolExecutor(8) as ex:
        got = [g for g in ex.map(peaks, todo) if g]
    ok(not got, '%d rises with peaks that never go under the target: within 100 rpm of spikeC 0, a reading later at most, 24 s where the readings between are just 1 C over%s' % (len(todo), ''.join('\n     ' + g for g in got[:12])))
    # heat that comes in short bursts again and again is no spike, whatever "Check every" is: only its first ones may be left out
    r = random.Random(3)
    calm_ = [round(r.uniform(63, 67), 1) for _ in range(100)]
    for hot, every in ((84, 3), (83, 3), (76, 7), (80, 2)):
        for step in (x for x in (3, 6, 8, 10, 15) if x * every <= 90):          # (one that comes less often than every 90 s is a spike each time)
            t = calm_ + [hot if i % every == 0 else 66 for i in range(100)]
            new, old = (run(exe, t, cfg={'avgSamples': 4, 'intervalSec': step, **x}, step=step)[0][100:] for x in ({}, {'spikeC': 0}))
            late = [i * step for i, (x, y) in enumerate(zip(new, old)) if x < y]
            ok(not late or late[-1] <= 90, 'a burst of %d C at every %dth reading, %d s apart: slower than with spikeC 0 for %d s, the last at %s s' % (hot, every, step, len(late) * step, late[-1] if late else '-'))
    # the same with uneven gaps, none longer than 90 s: the time runs from the last burst, also from one that counted
    def bursts(name, step, hot, base_, gaps, one=1, first=()):
        # `first`: what comes before them, heat that lasts or a reading that is lost; the bursts after it are as many as those after calm
        t, s, at = list(calm_), 0, set()
        for g in gaps:
            s += g
            at |= {s // step + k for k in range(one)}
        t += list(first) + [hot if i in at else r.choice(base_) for i in range(max(at) + 20)]
        # with learning off the fan goes by the readings alone; what the learner gives back is a rule of its own
        new, old = (run(exe, t, 35, cfg={'avgSamples': 4, 'intervalSec': step, 'learning': False, **x}, step=step)[0][100:] for x in ({}, {'spikeC': 0}))
        late = [i * step for i, (x, y) in enumerate(zip(new, old)) if x < y]
        left = sum('(short spike)' in x for x in run(exe, t, 35, cfg={'avgSamples': 4, 'intervalSec': step}, step=step)[1])
        return None if (not late or late[-1] <= gaps[0] + 120 + step * len(first)) and left <= 1 else '%s: %d left out, slower at %s s, the last at %s' % (name, left, late[:8], late[-1:])
    todo = [('listed', 6, 83, (69,), (30, 6, 54, 36, 24, 72, 6, 102 - 12), 1), ('listed', 3, 83, (69,), (15, 3, 27, 18, 12, 36, 3, 51), 1)]
    for step in (3, 6, 10):
        for hot, base_ in ((83, (69,)), (84, (66,)), (84, (69,)), (84, (63, 65, 67)), (80, (68, 69))):
            for one in (1, 2):
                for n in range(6):
                    todo.append(('%d s, %d over %s, %d long, no %d' % (step, hot, base_, one, n), step, hot, base_, [step * r.randint(2, 90 // step - 1) for _ in range(14)], one))
                todo.append(('%d s, %d over %s, %d long, even with a pause' % (step, hot, base_, one), step, hot, base_, ([step * 5] * 8 + [step * 8]) * 2, one))
                for what, first in (('after heat', [hot] * (42 // step + 1)), ('after a lost reading', ['-:-', hot]), ('after heat and a lost reading', [hot] * (42 // step + 1) + ['-:-'])):
                    for n in range(3):
                        todo.append(('%d s, %d over %s, %d long, %s, no %d' % (step, hot, base_, one, what, n), step, hot, base_, [step * r.randint(2, 90 // step - 1) for _ in range(14)], one, first))
    todo += [('listed after heat', 3, 83, (69,), (15, 3, 27, 18, 12, 36, 3, 51), 1, [83] * 14), ('listed after a lost reading', 3, 83, (69,), (15, 3, 27, 18, 12, 36, 3, 51), 1, ['-:-', 83])]
    with cf.ThreadPoolExecutor(8) as ex:
        got = [g for g in ex.map(lambda a: bursts(*a), todo) if g]
    ok(not got, '%d runs of bursts at uneven gaps up to 90 s: only the first one may be left out, and after 2 min never slower than with spikeC 0%s' % (len(todo), ''.join('\n     ' + g for g in got[:12])))
    # the owner's pattern among other ordinary readings: whatever they are, it takes only a part of the trim back, sets no floor, and
    # after 3 min the fan is as if there had been none
    def owner(q):
        kind, seed, name = q
        r = random.Random(seed)
        t = {'63 to 68': lambda: steady(480, seed), '64 to 69': lambda: steady(480, seed, 64, 69), 'and 71 before': lambda: steady(480, seed), '71 twice before': lambda: steady(480, seed), '71 before and after': lambda: steady(480, seed)}.get(kind, lambda: [round(r.gauss(*kind), 1) for _ in range(480)])()
        for i in {'and 71 before': (-4,), '71 twice before': (-12, -4), '71 before and after': (-4, 11)}.get(kind, ()):
            t[AT + i] = 71
        if max(t[AT + i] for i in (-1, 2, 4, 7)) > 73:
            return None  # an ordinary reading as hot as a spike among them: three hot ones in a row are heat, by the rule
        s = list(t)
        for i, v in ((0, 83), (1, 82), (3, 81), (5, 83), (6, 76)):
            s[AT + i] = v
        (new, log, learn), (none, log0, _) = (run(exe, x, 35, SETS[name]) for x in (s, t))
        if any('trim back to 0' in x or 'heat lasts' in x for x in log0):
            return None
        over = max(x - y for x, y in zip(new[AT + 67:], none[AT + 67:]))
        said = [x for x in log if 'trim back to 0' in x or 'heat lasts' in x]
        return '%s, seed %d, %s: %d rpm over; %s' % (kind, seed, name, over, said[:1]) if said or over > (400 if kind == (67, 2) else 300) else None
    todo = [(k, s, n) for k in ('63 to 68', '64 to 69', 'and 71 before', '71 twice before', '71 before and after', (65, 2), (66, 2), (67, 2), (65, 2.5)) for s in range(30) for n in ('calm', 'defaults')]
    with cf.ThreadPoolExecutor(8) as ex:
        got = [g for g in ex.map(owner, todo) if g]
    ok(not got, "%d days with the owner's spikes among other readings: a part of the trim, no floor, quiet again after 3 min%s" % (len(todo), ''.join('\n     ' + g for g in got[:12])))
    # spikeC 0: as in 2.2.0, or faster while it is well over the target (2.3.1)
    for t in (spiked(), [65.4] * AT + [97] + [62] * 60):
        k = 'off %d' % len(t)
        old = base(k, t, 35)
        new = run(exe, t, 35, {'spikeC': 0})[0]
        ok(all(x >= y for x, y in zip(new, old)) and new[:AT] == old[:AT] and new[-1] == old[-1], 'spikeC 0: the speeds of 2.2.0, at no poll slower, %d faster' % sum(x > y for x, y in zip(new, old)))
    # a floor of 0 an older version learned from a spike goes; one of heat that lasted stays, and so does another floor
    for spikes, floor, stays in ((None, 0, False), (True, 0, True), (None, -6, True)):
        ln = {'version': 1, 'resetAt': '', 'trims': {'Balanced': {'fan': floor}}, 'floors': {'Balanced': {'fan': floor}}, 'sens': {}, 'tau': {}, 'targets': {'Balanced': {'fan': {'cpu': TARGET}}}}
        _, log, learn = run(exe, [65.5] * 200, 35, learn=dict(ln, **({'spikes': True} if spikes else {})))
        got = learn['trims']['Balanced']['fan']
        ok((got == floor) == stays, 'a floor of %d%% from %s: the trim is at %s%% after 10 min at 4.5 C under' % (floor, 'this version' if spikes else 'an older version', got))
    if a.base:
        open(KEPT, 'w', newline='\n').write('{\n' + ',\n'.join('%s: %s' % (json.dumps(k), json.dumps(v, separators=(',', ':'))) for k, v in BASE.items()) + '\n}\n')
        print('what 2.2.0 does is in ' + KEPT)
    print('%d failed' % len(bad) if bad else 'all pass')
    return 1 if bad else 0


if __name__ == '__main__':
    sys.exit(main())
