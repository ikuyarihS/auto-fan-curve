"""Fault tests of the Rust control program on a simulated PC (FANCURVE_FAKE_HW: sensors in pc.json, one file per fan
control that outlives the program, as a chip's registers do). Every part is ended at a bad moment; the fans must be back
at the board's own setting or at 100% within seconds, the pump untouched, no process left. No hardware, no admin.

  py -3 tests/rust_faults.py --exe <fan-curve.exe> [--only <text>]      exit 0 = all pass
"""
import argparse, ctypes, ctypes.wintypes as W, json, os, re, shutil, subprocess, sys, tempfile, threading, time, uuid

k32 = ctypes.WinDLL('kernel32', use_last_error=True)
k32.OpenProcess.restype = W.HANDLE
k32.CreateToolhelp32Snapshot.restype = W.HANDLE
psapi = ctypes.WinDLL('psapi')


class PE(ctypes.Structure):
    _fields_ = [('dwSize', W.DWORD), ('cntUsage', W.DWORD), ('pid', W.DWORD), ('heap', ctypes.c_void_p), ('mod', W.DWORD), ('threads', W.DWORD), ('ppid', W.DWORD), ('pri', ctypes.c_long), ('flags', W.DWORD), ('exe', ctypes.c_wchar * 260)]


class PMC(ctypes.Structure):
    _fields_ = [('cb', W.DWORD), ('faults', W.DWORD)] + [(n, ctypes.c_size_t) for n in ('peak_ws', 'ws', 'a', 'b', 'c', 'd', 'pagefile', 'peak_pagefile', 'private')]


def snapshot():
    h = W.HANDLE(k32.CreateToolhelp32Snapshot(2, 0))
    e = PE()
    e.dwSize = ctypes.sizeof(PE)
    v = []
    ok = k32.Process32FirstW(h, ctypes.byref(e))
    while ok:
        v.append((e.pid, e.ppid, e.exe, e.threads))
        ok = k32.Process32NextW(h, ctypes.byref(e))
    k32.CloseHandle(h)
    return v


def usage(pid):
    """(private bytes, working set, handles, threads, cpu seconds) of a process"""
    h = W.HANDLE(k32.OpenProcess(0x1000, False, pid))
    if not h:
        return None
    m, n = PMC(), W.DWORD()
    m.cb = ctypes.sizeof(PMC)
    psapi.GetProcessMemoryInfo(h, ctypes.byref(m), m.cb)
    k32.GetProcessHandleCount(h, ctypes.byref(n))
    t = [W.FILETIME() for _ in range(4)]
    k32.GetProcessTimes(h, *[ctypes.byref(x) for x in t])
    k32.CloseHandle(h)
    cpu = sum(x.dwHighDateTime * 2 ** 32 + x.dwLowDateTime for x in t[2:]) / 1e7
    return m.private, m.ws, n.value, next((p[3] for p in snapshot() if p[0] == pid), 0), cpu


# The processes of this test run, by handle. A number or a name alone never says whose a process is; while its handle is
# open Windows gives its number to no other one. Nothing outside OWN is ever ended or counted.
OWN = {}
FILETIME_1970 = 116444736000000000


def born(h):
    t = [W.FILETIME() for _ in range(4)]
    return t[0].dwHighDateTime << 32 | t[0].dwLowDateTime if k32.GetProcessTimes(W.HANDLE(h), *[ctypes.byref(x) for x in t]) else 0


def ftime(t):
    return int(t * 1e7) + FILETIME_1970


BEGAN = ftime(time.time())


def own(pid, parent=None, by=None, exe=None):
    """takes a process in: started by `parent` (ours), or named in a file one of ours wrote at `by`, or run from `exe` (a copy
    in a folder of this run). False when it is another one that has the number now"""
    if pid in OWN:
        return True
    h = k32.OpenProcess(0x101001, False, pid)
    if not h:
        return False
    b = born(h)
    good = b >= (born(OWN[parent]) if parent else BEGAN) and (by is None or b <= ftime(by) + 200000)
    if good and exe:
        s, n = ctypes.create_unicode_buffer(1024), W.DWORD(1024)
        good = k32.QueryFullProcessImageNameW(W.HANDLE(h), 0, s, ctypes.byref(n)) and os.path.normcase(s.value) == os.path.normcase(exe)
    if good:
        OWN[pid] = h
    else:
        k32.CloseHandle(W.HANDLE(h))
    return bool(good)


def running(pid):
    return pid in OWN and k32.WaitForSingleObject(W.HANDLE(OWN[pid]), 0) == 258


def kill(pid):
    return pid in OWN and k32.TerminateProcess(W.HANDLE(OWN[pid]), 9) != 0


def children(pid, exe):
    """the running programs one of ours started, also after its own end"""
    now = time.time()
    return [p[0] for p in snapshot() if p[1] == pid and p[2].lower() == os.path.basename(exe).lower() and own(p[0], pid, now) and running(p[0])] if pid in OWN else []


def noted(d, ext):
    """[(when, pid)] of the stand-in programs that left their number as a file name in `d`"""
    v = []
    for f in os.listdir(d):
        if f.endswith(ext):
            t = os.path.getmtime(os.path.join(d, f))
            own(int(f[:-len(ext)]), by=t)
            v.append((t, int(f[:-len(ext)])))
    return sorted(v)


PUMP = 'System Fan #4 / Pump'


class Pc:
    """a simulated PC with its own folder, config and lock"""

    def __init__(self, exe, cfg=None, env=None):
        self.exe = exe
        self.dir = tempfile.mkdtemp(prefix='fancurve-fault-')
        self.hw = os.path.join(self.dir, 'hw')
        os.mkdir(self.hw)
        self.pc = {'cpu': {'name': 'Fake CPU', 'temps': {'Core (Tctl/Tdie)': 60.5}, 'power': {'Package': 60}, 'load': {'CPU Total': 20}}, 'gpu': {'name': 'Fake GPU', 'temps': {'GPU Core': 50}, 'load': {'GPU Core': 10}},
                   'board': {'temps': {'System': 40}}, 'headers': [{'name': 'CPU Fan', 'rpm': 1000}, {'name': 'System Fan #1', 'rpm': 900}, {'name': PUMP, 'rpm': 3100}, {'name': 'System Fan #2', 'rpm': 0}]}
        self.set()
        self.cfg = os.path.join(self.dir, 'fan-curve.json')
        json.dump(dict({'backend': 'lhm', 'intervalSec': 1, 'ambientEnabled': False, 'perHeader': True, 'autoProfile': {'enabled': False}}, **(cfg or {})), open(self.cfg, 'w'))
        self.env = dict(os.environ, FANCURVE_FAKE_HW=self.hw, FANCURVE_TEST_MUTEX=uuid.uuid4().hex, FANCURVE_TEST_HANGMS='3000', FANCURVE_TEST_PAUSEMS='2000', FANCURVE_TEST_BATTERY='0')
        self.env.update(env or {})
        self.pids = set()

    def set(self, **k):
        self.pc.update(k)
        t = os.path.join(self.hw, 'pc.tmp')
        json.dump(self.pc, open(t, 'w'))
        for _ in range(500):
            try:
                os.replace(t, os.path.join(self.hw, 'pc.json'))
                return
            except PermissionError:
                time.sleep(0.02)
        raise RuntimeError('pc.json could not be written: the test proves nothing')

    def start(self, *a):
        self.p = subprocess.Popen([self.exe, '-Config', self.cfg] + list(a), env=self.env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, stdin=subprocess.DEVNULL, creationflags=0x08000000)
        own(self.p.pid)
        self.pids.add(self.p.pid)
        return self.p

    def run(self, *a):
        return subprocess.run([self.exe, '-Config', self.cfg] + list(a), env=self.env, capture_output=True, text=True, creationflags=0x08000000, timeout=60)

    def loop(self):
        """the control loop the watcher runs now"""
        c = children(self.p.pid, self.exe)
        self.pids.update(c)
        return c[0] if c else None

    def ctl(self):
        v = []
        for i in range(4):
            for _ in range(20):
                try:
                    v.append(open(os.path.join(self.hw, '%d.ctl' % i)).read())
                    break
                except (OSError, PermissionError):
                    time.sleep(0.01)
            else:
                v.append('?')
        return v

    def log(self):
        p = os.path.join(self.dir, 'fan-curve.log')
        return open(p, encoding='utf-8').read() if os.path.exists(p) else ''

    def until(self, f, sec):
        t0 = time.time()
        while time.time() - t0 < sec:
            if f():
                return time.time() - t0
            time.sleep(0.05)
        return None

    driven = lambda s: s.until(lambda: all(c.startswith('soft') for c in s.ctl()[:2]), 15)
    AUTO = ['auto 40', 'auto 41', 'auto 42', 'auto 43']

    def left(self):
        """[(pid,)] of this PC's programs that still run, with all they started"""
        for p in list(self.pids):
            self.pids.update(children(p, self.exe))
        return [(p,) for p in self.pids if running(p)]

    def end(self):
        for p in self.left():
            kill(p[0])
        for _ in range(20):
            try:
                shutil.rmtree(self.dir)
                return
            except OSError:
                time.sleep(0.1)


def rd(p):
    """a JSON file another program writes now"""
    try:
        return json.load(open(p, encoding='utf-8-sig'))
    except (OSError, ValueError):
        return {}


tests = []
bad = 0
# lines of failed checks of the test that runs now, told at its end: one that was held up is run again
red = []
# seconds this program stood still: another one paused it (a PC that holds its jobs while a game runs or the disk is busy), or
# the PC slept. Every limit in here is a time on the clock, so a check that fails then says nothing about the fan program
still = [0.0]


def watch_the_clock():
    was = time.time()
    while True:
        time.sleep(0.1)
        now = time.time()
        if now - was > 1.5:
            still[0] += now - was
        was = now


def test(f):
    tests.append(f)
    return f


def ok(c, what):
    global bad
    if c:
        print('PASS ' + what)
    else:
        red.append(what)
        bad += 1
    return c


def handed_back(pc, sec, what):
    t = pc.until(lambda: pc.ctl() == Pc.AUTO, sec)
    ok(t is not None, '%s: every header is back at the board within %d s (%s)' % (what, sec, '%.1f s' % t if t is not None else ' '.join(pc.ctl())))


@test
def stop_request(mk):
    pc = mk()
    pc.start()
    ok(pc.driven() is not None, 'stop: the loop drives both fans (%s)' % ' '.join(pc.ctl()))
    ok(pc.ctl()[2:] == Pc.AUTO[2:], 'stop: the pump and the empty header are never written')
    pc.loop()
    open(os.path.join(pc.dir, 'fan-curve.stop'), 'w').close()
    handed_back(pc, 5, 'stop')
    ok(pc.until(lambda: not pc.left(), 5) is not None and pc.p.wait() == 0, 'stop: watcher and loop ended, exit 0')
    ok('exit: fan headers back to the board default (lhm, per header)' in pc.log() and not os.path.exists(os.path.join(pc.dir, 'fan-defaults.json')), 'stop: the log says so and no record is left')


def broken(mk, name, breaks, why):
    pc = mk()
    pc.start()
    pc.driven()
    a = pc.loop()
    breaks(pc, a)
    handed_back(pc, 7, name)
    pc.set(crash=False, hang=False, panic=False)
    ok(pc.until(lambda: pc.loop() not in (None, a), 12) is not None and pc.driven() is not None, '%s: the watcher started the loop again and it drives the fans' % name)
    ok(re.search(why, pc.log()) is not None, '%s: the log names it' % name)
    ok(pc.ctl()[2:] == Pc.AUTO[2:], name + ': the pump was never written')
    pc.loop()
    open(os.path.join(pc.dir, 'fan-curve.stop'), 'w').close()
    ok(pc.until(lambda: not pc.left(), 6) is not None and pc.ctl() == Pc.AUTO, name + ': stopped afterwards, nothing left')


@test
def own_console(mk):
    """the scheduled task gives the program a console window of its own: it must be gone, the loop running, and still stoppable"""
    u32 = ctypes.WinDLL('user32')
    pc = mk()
    si = subprocess.STARTUPINFO(dwFlags=subprocess.STARTF_USESHOWWINDOW, wShowWindow=0)
    pc.p = subprocess.Popen([pc.exe, '-Config', pc.cfg], env=pc.env, startupinfo=si, creationflags=subprocess.CREATE_NEW_CONSOLE)
    own(pc.p.pid)
    pc.pids.add(pc.p.pid)
    ok(pc.driven() is not None, 'own console: the loop drives the fans')
    pc.loop()

    def windows():
        v = []

        def each(h, _):
            n, p = ctypes.create_unicode_buffer(64), W.DWORD()
            u32.GetClassNameW(W.HWND(h), n, 64)
            u32.GetWindowThreadProcessId(W.HWND(h), ctypes.byref(p))
            if n.value == 'ConsoleWindowClass':
                v.append(p.value)
            return True
        u32.EnumWindows(ctypes.WINFUNCTYPE(W.BOOL, W.HWND, W.LPARAM)(each), 0)
        return v
    ok(pc.until(lambda: pc.p.pid not in windows(), 3) is not None, 'own console: no console window is left')
    ok(running(pc.p.pid), 'own console: the watcher runs on without it')
    a = pc.loop()
    kill(a)
    ok(pc.until(lambda: 'watcher: started again in' in pc.log(), 6) is not None, 'own console: the watcher still logs and starts the loop again')
    ok(pc.driven() is not None, 'own console: driven again')
    pc.loop()
    open(os.path.join(pc.dir, 'fan-curve.stop'), 'w').close()
    ok(pc.until(lambda: not pc.left(), 6) is not None, 'own console: Turn off ends it')


@test
def goes_first(mk):
    """the task scheduler starts its programs below normal, with slow disk access: the watcher and the loop put that right"""
    nt = ctypes.WinDLL('ntdll')
    k = ctypes.WinDLL('kernel32', use_last_error=True)
    k.GetCurrentProcess.restype = k.OpenProcess.restype = W.HANDLE
    me = W.HANDLE(k.GetCurrentProcess())

    def put(what, v):
        nt.NtSetInformationProcess(me, what, ctypes.byref(ctypes.c_ulong(v)), 4)

    def has(pid):
        h, v = W.HANDLE(k.OpenProcess(0x1000, False, pid)), []
        for what in (33, 39):
            x = ctypes.c_ulong()
            nt.NtQueryInformationProcess(h, what, ctypes.byref(x), 4, None)
            v.append(x.value)
        v.append(k.GetPriorityClass(h))
        k.CloseHandle(h)
        return v
    pc = mk()
    # a child takes these over
    put(33, 1), put(39, 2)
    try:
        slow = has(os.getpid())[:2]
        pc.p = subprocess.Popen([pc.exe, '-Config', pc.cfg], env=pc.env, creationflags=0x4000 | subprocess.CREATE_NO_WINDOW)
    finally:
        put(33, 2), put(39, 5)
    own(pc.p.pid)
    pc.pids.add(pc.p.pid)
    ok(slow == [1, 2], f'goes first: the test starts it slow {slow}')
    ok(pc.driven() is not None, 'goes first: the loop drives the fans')
    a = pc.loop()
    ok(has(pc.p.pid) == [2, 5, 0x8000], f'goes first: the watcher {has(pc.p.pid)}')
    ok(has(a) == [2, 5, 0x8000], f'goes first: the loop {has(a)}')


@test
def loop_killed(mk):
    broken(mk, 'loop killed', lambda pc, a: kill(a), 'watcher: the control loop ended with code 9')


@test
def loop_crash(mk):
    broken(mk, 'loop crashed', lambda pc, a: pc.set(crash=True), 'watcher: the control loop ended with code')


@test
def loop_hang(mk):
    broken(mk, 'loop hung in a driver call', lambda pc, a: pc.set(hang=True), 'gave no sign of life for 3 s and was ended')


@test
def loop_panic(mk):
    pc = mk()
    pc.start()
    pc.driven()
    pc.set(panic=True)
    handed_back(pc, 12, 'defect in a poll')
    ok('error: internal' in pc.log(), 'defect in a poll: logged as an error, the loop goes on')


@test
def growing_pause(mk):
    pc = mk()
    pc.start()
    pc.driven()
    pc.set(crash=True)
    t = pc.until(lambda: pc.log().count('watcher: started again in') >= 3, 25)
    s = [float(x) for x in re.findall(r'started again in ([\d.]+) s', pc.log())]
    ok(t is not None and s[:3] == [2, 4, 8], 'crash loop: the pause grows (%s s), never a tight loop' % s)
    ok(pc.ctl() == Pc.AUTO, 'crash loop: the fans stay with the board meanwhile')
    pc.loop()
    open(os.path.join(pc.dir, 'fan-curve.stop'), 'w').close()
    ok(pc.until(lambda: not pc.left(), 5) is not None, 'crash loop: Turn off ends the watcher during the pause')


@test
def watcher_killed(mk):
    pc = mk()
    pc.start()
    pc.driven()
    pc.loop()
    kill(pc.p.pid)
    handed_back(pc, 5, 'watcher killed')
    ok(pc.until(lambda: not pc.left(), 5) is not None, 'watcher killed: the loop ended too')


@test
def both_killed(mk):
    pc = mk()
    pc.start()
    pc.driven()
    a = pc.loop()
    kill(pc.p.pid)
    kill(a)
    time.sleep(0.5)
    ok(pc.ctl()[0].startswith('soft'), 'both killed: nobody is left to hand the fans back (%s)' % pc.ctl()[0])
    r = pc.run('-RestoreAuto')
    ok(r.returncode == 0 and pc.ctl() == Pc.AUTO, 'both killed: -RestoreAuto hands them back from the record (exit %d, %s)' % (r.returncode, ' '.join(pc.ctl())))
    # a header left at an old percent and no longer driven after the next start
    pc.start()
    pc.driven()
    a = pc.loop()
    kill(pc.p.pid)
    kill(a)
    c = json.load(open(pc.cfg))
    json.dump(dict(c, headers=[{'match': 'CPU Fan', 'role': 'ignore'}, {'match': 'System Fan #1', 'role': 'case'}]), open(pc.cfg, 'w'))
    pc.start()
    ok(pc.until(lambda: pc.ctl()[0] == 'auto 40' and pc.ctl()[1].startswith('soft'), 8) is not None, 'both killed: the next start first hands back a header it no longer drives (%s)' % ' '.join(pc.ctl()))
    json.dump(c, open(pc.cfg, 'w'))
    pc.driven()
    pc.loop()
    open(os.path.join(pc.dir, 'fan-curve.stop'), 'w').close()
    pc.until(lambda: not pc.left(), 6)
    # the next start must not take the leftover percent for the board's own setting
    pc.start()
    pc.driven()
    a = pc.loop()
    kill(pc.p.pid)
    kill(a)
    pc.start()
    time.sleep(3)
    pc.loop()
    open(os.path.join(pc.dir, 'fan-curve.stop'), 'w').close()
    handed_back(pc, 6, 'both killed, then a normal run')


@test
def sensor_loss(mk):
    pc = mk()
    pc.start()
    pc.driven()
    pc.set(cpu={'name': 'Fake CPU', 'temps': {'Core (Tctl/Tdie)': None}})
    t = pc.until(lambda: pc.ctl()[:2] == ['soft 100', 'soft 100'], 6)
    ok(t is not None, 'sensor loss: both fans at 100%% within %.1f s' % (t or 0))
    pc.set(gpu={'name': 'Fake GPU', 'temps': {}})
    time.sleep(3)
    ok(pc.ctl()[:2] == ['soft 100', 'soft 100'] and pc.ctl()[2] == 'auto 42', 'sensor loss: no temp at all: still 100%, the pump untouched')


@test
def ceiling(mk):
    pc = mk()
    pc.start()
    pc.driven()
    pc.set(cpu={'name': 'Fake CPU', 'temps': {'Core (Tctl/Tdie)': 95}})
    ok(pc.until(lambda: pc.ctl()[:2] == ['soft 100', 'soft 100'], 10) is not None, 'hard ceiling: 95 C runs both fans at 100%')


@test
def write_fails(mk):
    pc = mk()
    pc.start()
    pc.driven()
    pc.set(failSet=['CPU Fan'], cpu={'name': 'Fake CPU', 'temps': {'Core (Tctl/Tdie)': 80}})
    ok(pc.until(lambda: pc.ctl()[0] == 'auto 40', 10) is not None and pc.ctl()[1].startswith('soft') and pc.ctl()[2:] == Pc.AUTO[2:], 'failed writes: that header is back at the board, the other one is driven (%s)' % ' '.join(pc.ctl()))
    ok('headers: CPU Fan: 3 errors in a row' in pc.log(), 'failed writes: the log names it')


@test
def default_fails(mk):
    pc = mk()
    pc.start()
    pc.driven()
    pc.loop()
    pc.set(failDefault=['CPU Fan'])
    time.sleep(1.5)
    open(os.path.join(pc.dir, 'fan-curve.stop'), 'w').close()
    ok(pc.until(lambda: pc.ctl()[0] == 'soft 100' and pc.ctl()[1] == 'auto 41', 6) is not None, 'the board does not take a header back: it runs at 100%% (%s)' % ' '.join(pc.ctl()))
    ok('partly back to the board default' in pc.log(), 'the log says partly, never done')


@test
def pump_fixed(mk):
    pc = mk({'headers': [{'match': PUMP, 'role': 'pump', 'pumpFixedPct': 80}, {'match': 'CPU Fan', 'role': 'radiator'}, {'match': 'System Fan #1', 'role': 'case'}]})
    pc.start()
    pc.driven()
    ok(pc.until(lambda: pc.ctl()[2] == 'soft 80', 5) is not None, 'pumpFixedPct: the opted-in pump is held at 80%')
    kill(pc.loop())
    handed_back(pc, 6, 'pumpFixedPct, loop killed')


@test
def lost_control(mk):
    pc = mk({'verifyEveryLoops': 2})
    pc.start()
    pc.driven()
    open(os.path.join(pc.hw, '0.ctl'), 'w').write('auto 40')
    ok(pc.until(lambda: pc.ctl()[0].startswith('soft'), 6) is not None, 'another tool or a sleep took the header: written again within the check')


@test
def shadow(mk):
    pc = mk()
    # what a running program holds: the shadow must not change one byte of it
    pc.start()
    pc.driven()
    pc.loop()
    names = ('fan-learn.json', 'fan-control.json', 'hardware.json', 'fan-curve.json')
    was = {n: open(os.path.join(pc.dir, n)).read() for n in names if os.path.exists(os.path.join(pc.dir, n))}
    s = subprocess.Popen([pc.exe, '-Config', pc.cfg, '-Shadow'], env=dict(pc.env, FANCURVE_FAKE_HW=pc.hw), stdout=subprocess.DEVNULL, creationflags=0x08000000)
    own(s.pid)
    pc.pids.add(s.pid)
    sd = os.path.join(pc.dir, 'shadow')
    ok(pc.until(lambda: os.path.exists(os.path.join(sd, 'fan-status.json')), 8) is not None, 'shadow: runs beside the live loop and writes its own files')
    open(os.path.join(pc.dir, 'fan-curve.stop'), 'w').close()
    handed_back(pc, 5, 'live loop stopped')
    pc.set(cpu={'name': 'Fake CPU', 'temps': {'Core (Tctl/Tdie)': 95}})
    time.sleep(4)
    lg = open(os.path.join(sd, 'fan-curve.log'), encoding='utf-8').read()
    ok(pc.ctl() == Pc.AUTO and 'dry-run: would set CPU Fan 100%' in lg, 'shadow: decides 100% at 95 C and writes no fan')
    ok(all(open(os.path.join(pc.dir, n)).read() == t for n, t in was.items()), 'shadow: the live files are unchanged')
    open(os.path.join(sd, 'fan-curve.stop'), 'w').close()
    ok(pc.until(lambda: s.poll() is not None, 5) is not None and pc.ctl() == Pc.AUTO, 'shadow: its own stop file ends it')


RAZER = r'''param([Parameter(ValueFromRemainingArguments = $true)]$a)
$d = Split-Path -Parent $MyInvocation.MyCommand.Path; $l = $a -join ' '
[IO.File]::AppendAllText("$d\calls.txt", "$l`n")
if (Test-Path "$d\hang") { [IO.File]::WriteAllText("$d\$PID.pid", ''); Start-Sleep 600 }
$r = if (Test-Path "$d\rpm") { [int][IO.File]::ReadAllText("$d\rpm") } else { 0 }
if ($l -match 'fan rpm (\d+)') { [IO.File]::WriteAllText("$d\rpm", $Matches[1]) }
if ($l -match 'fan auto') { Remove-Item "$d\rpm" -ErrorAction SilentlyContinue }
if ($l -match ' cmd ' -and (Test-Path "$d\noread")) { exit 3 }
if ($l -match '0x0d82') { "Response Packet { status: 2, args: [0, 1, 0, $([int]($r -gt 0))] }" }
if ($l -match '0x0d81') { "Response Packet { status: 2, args: [0, 1, $($r / 100)] }" }
'''


@test
def razer(mk):
    pc = mk({'backend': 'razer', 'perHeader': False, 'hysteresisC': 3, 'rampDownEverySec': 2, 'curve': [[50, 2600], [60, 3000], [68, 3500], [86, 5000]]}, {'FANCURVE_TEST_RAZERMS': '3000', 'FANCURVE_TEST_HANGMS': '9000'})
    cli = os.path.join(pc.dir, 'razer-cli.ps1')
    open(cli, 'w').write(RAZER)
    c = json.load(open(pc.cfg))
    json.dump(dict(c, razerCli=cli), open(pc.cfg, 'w'))
    calls = lambda: open(os.path.join(pc.dir, 'calls.txt')).read() if os.path.exists(os.path.join(pc.dir, 'calls.txt')) else ''
    pc.start()
    # the stand-in razer-cli is a PowerShell script: slow to start on a busy PC
    ok(pc.until(lambda: 'fan rpm' in calls() and os.path.exists(os.path.join(pc.dir, 'rpm')), 40) is not None, 'razer: the loop sets an rpm')
    # the window reads this: a steady fan writes no line in the log, so the file must follow the sensors by itself
    now = lambda: (rd(os.path.join(pc.dir, 'fan-auto.json')) or {}).get('now') or {}
    cpu = lambda t: pc.set(cpu={'name': 'Fake CPU', 'temps': {'Core (Tctl/Tdie)': t}})
    polls = lambda: [x for x in pc.log().splitlines() if x[20:].startswith('cpu=')]
    pc.until(lambda: now().get('cpu') == 60.5 and now().get('rpm') == 3000 and now().get('why') == '', 40)
    was = len(polls())
    cpu(60.8)
    ok(was > 0 and pc.until(lambda: now().get('cpu') == 60.8 and now().get('rpm') == 3000, 15) is not None and len(polls()) == was, 'razer: fan-auto.json has the reading of now, with no new line in the log')
    # cools one step under the curve point and comes back to it: the log's last line still says why the fan was over the curve
    cpu(64)
    pc.until(lambda: (now().get('rpm') or 0) > 3000 and now().get('avg') == 64, 20)
    cpu(57.5)
    ok(pc.until(lambda: re.match(r'Cooling down: 3000 rpm, 2900 in about \d+ s$', now().get('why') or '') and now().get('rpm') == 3000 and now().get('curve') == 2900, 30) is not None and 'why="Cooling down' in polls()[-1], 'razer: fan-auto.json says why the fan is over the curve')
    cpu(60)
    ok(pc.until(lambda: now().get('cpu') == 60 and now().get('avg') == 60 and now().get('why') == '' and now().get('curve') == 3000, 20) is not None and 'why="Cooling down' in polls()[-1], 'razer: back on the curve, no reason any more, though the log still ends with one')
    kill(pc.loop())
    ok(pc.until(lambda: 'auto fan auto' in calls() and not os.path.exists(os.path.join(pc.dir, 'rpm')), 12) is not None, 'razer, loop killed: the watcher puts the fan back in auto')
    ok(pc.ctl() == Pc.AUTO, 'razer: no board header is written on a laptop')
    pc.until(lambda: 'fan rpm' in calls().split('auto fan auto')[-1], 20)
    open(os.path.join(pc.dir, 'hang'), 'w').close()
    pid = pc.until(lambda: noted(pc.dir, '.pid'), 25)
    ok(pid is not None and pc.until(lambda: not [p for _, p in noted(pc.dir, '.pid') if running(p)], 8) is not None, 'razer-cli hangs: ended at its limit, nothing of it left')
    ok(pc.until(lambda: 'did not answer in 3 s and was ended; next try in 5 s' in pc.log(), 5) is not None, 'razer-cli hangs: a pause before the next try')
    os.remove(os.path.join(pc.dir, 'hang'))
    pc.loop()
    open(os.path.join(pc.dir, 'fan-curve.stop'), 'w').close()
    ok(pc.until(lambda: not pc.left(), 20) is not None and not os.path.exists(os.path.join(pc.dir, 'rpm')), 'razer: stopped, the fan in auto, nothing left')


@test
def no_tach(mk):
    pc = mk({'perHeader': False}, {'FANCURVE_TEST_BATTERY': '1'})
    pc.set(headers=[dict(h, rpm=0) for h in pc.pc['headers']])
    pc.start()
    f = lambda: rd(os.path.join(pc.dir, 'fan-auto.json')).get('now') or {}
    ok(pc.until(lambda: f().get('cpu') == 60.5, 20) is not None and 'fan=-' in pc.log() and f().get('rpm') is None, 'no fan gives a speed: fan-auto.json has none, not the one that was set')


# ---- an unread sensor, a hung helper: never a slower fan ----
class Sim:
    """one run on the simulated clock; the speed of every fan at every poll"""

    def __init__(self, exe, rows, kind='lap', cfg=None, control=None, files=None, edits=None, load=None, rpm=None):
        self.dir = tempfile.mkdtemp(prefix='fancurve-sim-')
        c = {'ambientEnabled': False, 'autoProfile': {'enabled': False}, 'mode': 'target' if kind == 'tgt' else 'curve',
             'headers': [{'match': 'CPU Optional Fan', 'role': 'radiator', 'source': ['cpu', 'gpu']}, {'match': 'System Fan #1', 'role': 'case', 'source': ['gpu', 'board']}]}
        json.dump(dict(c, **(cfg or {})), open(os.path.join(self.dir, 'fan-curve.json'), 'w'))
        for n, v in (files or {}).items():
            json.dump(v, open(os.path.join(self.dir, n), 'w'))
        fx = {'load': load or [], 'control': control or [{'poll': 0, 'json': {'learning': False}}]}
        a = [exe, '-Config', os.path.join(self.dir, 'fan-curve.json')]
        if kind == 'pc':
            fx.update(headers=[{'name': 'System Fan #1', 'rpm': rpm or [1310]}, {'name': 'CPU Optional Fan', 'rpm': [1400]}], temps=[{'cpu': r[0], 'gpu': r[1], 'board': 40} for r in rows], edits=edits or [])
            a += ['-SimHeaders']
        else:
            t = lambda v: '-' if v is None else str(v)
            a += ['-SimTemps', ','.join(t(r[0]) + ':' + t(r[1]) for r in rows), '-SimLoad']
        p = os.path.join(self.dir, 'fx.json')
        json.dump(fx, open(p, 'w'))
        self.out = subprocess.run(a + [p], env=dict(os.environ, FANCURVE_TEST_BATTERY='0', FANCURVE_SIM_START='2026-01-05T08:00:00', FANCURVE_NO_HW='1'), capture_output=True, text=True, creationflags=0x08000000, timeout=60).stdout
        rd = lambda n: json.load(open(os.path.join(self.dir, n), encoding='utf-8-sig')) if os.path.exists(os.path.join(self.dir, n)) else {}
        self.auto, self.learn = rd('fan-auto.json'), rd('fan-learn.json')
        shutil.rmtree(self.dir, ignore_errors=True)
        n = len(rows)
        if kind != 'pc':
            self.s = {'fan': [int(x or y) for x, y in re.findall(r' cpu=\S* gpu=\S* (?:avg=\S+ )?(?:-> (\d+) rpm|target=(\d+) )', self.out)]}
        else:
            self.s = {'CPU Optional Fan': [0] * n, 'System Fan #1': [0] * n}
            for h, m, sec, f, p in re.findall(r'(?m)^\S+ (\d\d):(\d\d):(\d\d) mock: set (CPU Optional Fan|System Fan #1) (\d+)%', self.out):
                k = (int(h) * 3600 + int(m) * 60 + int(sec) - 28800) // 3
                self.s[f][k:] = [int(p)] * (n - k)
        self.good = all(len(v) == n for v in self.s.values())
        # the polls the ceiling came on and went off
        self.polls = [i for i, on in enumerate(x) if on] if (x := [' ceiling="' in l for l in self.out.splitlines() if re.match(r'\S+ \S+ cpu=', l)]) else []


GONE = None
LOST = r'%s not read since \d\d:\d\d:\d\d, its last value %s still counts; turning fan control off and on ends it'


@test
def unread_never_slower(mk):
    """the same temps with and without lost readings: at no poll and on no fan slower"""
    n, at = 24, 8
    lost = {'once': lambda i: i == at, 'gone': lambda i: i >= at, 'on and off': lambda i: i >= at and (i - at) % 4 < 3, 'back': lambda i: at <= i < 18}
    seen, slow = 0, []
    for kind in ('lap', 'tgt', 'pc'):
        for c, g in ((60, 84), (84, 60), (60, 92), (92, 60), (78, 50)):
            whole = Sim(mk.exe, [(c, g)] * n, kind)
            for ln, f in lost.items():
                for who in ('cpu', 'gpu', 'both'):
                    s = Sim(mk.exe, [(GONE if f(i) and who != 'gpu' else c, GONE if f(i) and who != 'cpu' else g) for i in range(n)], kind)
                    for k in s.s:
                        seen += 1
                        w = [i for i in range(n) if s.good and whole.good and s.s[k][i] < whole.s[k][i]]
                        if w or not (s.good and whole.good):
                            slow.append('%s CPU %d GPU %d, %s %s, %s: poll %s, %s for %s' % (kind, c, g, who, ln, k, w, s.s[k], whole.s[k]))
    ok(seen == 240 and not slow, 'readings lost once, for good, on and off, and back: %d runs of a fan, %d slower than with every reading%s' % (seen, len(slow), ''.join('\n     ' + x for x in slow[:4])))
    # a trim and a floor learned at a load, the steps back, a target changed and a profile switched after the loss
    fans, slow, seen = ('fan', 'CPU Optional Fan', 'System Fan #1'), [], 0
    pr = lambda t: {'Balanced': {'cpuTargetC': t, 'gpuTargetC': t + 3, 'learnDownPct': 20}, 'Quiet': {'cpuTargetC': 78, 'gpuTargetC': 78, 'learnDownPct': 20}}
    for kind in ('lap', 'pc'):
        for trim in (-15, 0, 8):
            for c, g in ((80, 45), (45, 81), (76, 77), (72, 79), (68, 60), (60, 72)):
                for who in ('cpu', 'gpu'):
                    for what in ('', 'target up', 'target down', 'switch'):
                        if kind == 'lap' and what.startswith('target'):
                            continue
                        ln = {'version': 1, 'resetAt': '', 'trims': {p: {f: trim for f in fans} for p in pr(0)}, 'floors': {}, 'sens': {}, 'tau': {f: 60 for f in fans}, 'targets': {p: {f: {'cpu': t['cpuTargetC'], 'gpu': t['gpuTargetC']} for f in fans} for p, t in pr(75).items()}}
                        hd = [{'match': 'CPU Optional Fan', 'role': 'radiator', 'source': ['cpu', 'gpu']}, {'match': 'System Fan #1', 'role': 'case', 'source': ['gpu', 'cpu']}]
                        t2 = {'target up': 80, 'target down': 69}.get(what)
                        run = lambda gone: Sim(mk.exe, [(GONE if gone and who == 'cpu' and i >= 8 else c, GONE if gone and who == 'gpu' and i >= 8 else g) for i in range(80)], kind, cfg={'profiles': pr(75), 'headers': hd}, files={'fan-learn.json': ln},
                                               control=[{'poll': 0, 'json': {'learning': True}}] + ([{'poll': 20, 'json': {'pin': 'Quiet'}}, {'poll': 50, 'json': {'pin': None}}] if what == 'switch' else []), edits=[{'poll': 20, 'profiles': pr(t2), 'headers': hd}] if t2 else None)
                        a, b = run(False), run(True)
                        for f in a.s:
                            seen += 1
                            # a laptop's step down waits 15 s from the last rise: the fan that rose later keeps its speed up to 9 s
                            # longer after a switch, one step at most
                            late = lambda i: kind == 'lap' and what == 'switch' and i % 30 in (20, 21, 22) and b.s[f][i] >= a.s[f][i] - 200
                            w = [i for i in range(80) if b.s[f][i] < a.s[f][i] and not late(i)] if a.good and b.good else ['?']
                            if w:
                                slow.append('%s trim %d CPU %d GPU %d, %s lost, %s, %s: polls %s, %s for %s' % (kind, trim, c, g, who, what, f, w, b.s[f][::4], a.s[f][::4]))
    ok(seen == 360 and not slow, 'the same with the learner on, from a learned trim, target and profile changed after the loss: %d runs of a fan, %d slower%s' % (seen, len(slow), ''.join('\n     ' + x for x in slow[:4])))
    # the learner still steps back on the temp that reads
    ln = {'version': 1, 'resetAt': '', 'trims': {'Balanced': {f: -15 for f in fans}}, 'floors': {}, 'sens': {}, 'tau': {}, 'targets': {}}
    for kind, f in (('lap', 'fan'), ('pc', 'CPU Optional Fan')):
        s = Sim(mk.exe, [(80, 45 if i < 4 else GONE) for i in range(60)], kind, cfg={'profiles': pr(75)}, files={'fan-learn.json': ln}, control=[{'poll': 0, 'json': {'learning': True}}])
        ok(s.good and s.learn['trims']['Balanced'][f] >= 0 and s.s[f][-1] > s.s[f][5], 'trim -15, target 75, GPU 45 C then lost, CPU 80 C (%s): the trim goes back to %s, the fan from %s to %s' % (kind, s.learn['trims']['Balanced'][f], s.s[f][5], s.s[f][-1]))
        ok([re.fullmatch(LOST % ('GPU temp', r'45\.0 C'), r['text']) is not None for r in s.auto['lost']] == [True], '    named in the status: %s' % s.auto['lost'][0]['text'])
        ok(s.auto['lost'][0]['text'] in next(r['note'] for r in s.auto['fans'] if r['name'] == f), '    and in the note of the fan')
    # the GPU load is a reading too: a profile it picked stays, and a fan taken for stalled stays at its max with no rpm
    lap = {'mode': 'curve', 'autoProfile': {'enabled': True, 'everySec': 3, 'loadSec': 6, 'holdSec': 9, 'rules': [{'profile': 'Game', 'gpuLoadPct': 80}]}}
    ld = lambda gone: [{'processes': [], 'gpuLoad': GONE if gone and i >= 20 else 95} for i in range(50)]
    a, b = (Sim(mk.exe, [(60, 60)] * 50, 'lap', cfg=lap, load=ld(g)) for g in (False, True))
    ok(a.s == b.s and b.auto['profile'] == 'Game' and 'GPU load not read since' in b.auto['lost'][0]['text'], 'the GPU load is not read any more: the profile it picked stays (%s)' % b.auto['profileWhy'])
    s = Sim(mk.exe, [(55, 50)] * 40, 'pc', rpm=[1300] * 10 + [0] * 5 + [GONE] * 25)
    ok(s.good and min(s.s['System Fan #1'][12:]) == max(s.s['System Fan #1']) > s.s['System Fan #1'][5], 'a stalled fan whose rpm is not read any more stays at its max (%s)' % s.s['System Fan #1'][::5])
    for kind in ('lap', 'pc'):
        b, s = (Sim(mk.exe, [(55, GONE if gone and i >= 8 else 72) for i in range(90)], kind, control=[{'poll': 0, 'json': {'learning': True}}]) for gone in (False, True))
        ok(all(min(s.s[k][8:]) >= min(b.s[k][7], min(b.s[k][8:])) for k in s.s) and s.good, 'the learner takes nothing off for a cool CPU while the GPU at 72 C is not read (%s)' % kind)


@test
def ceiling_holds(mk):
    """rows, the first poll at full speed, the poll that lets go (None: to the end)"""
    k = [(60, 50)] * 4
    for what, rows, fire, rel in (
            ('GPU 92 C, then never read again', k + [(60, 92)] * 2 + [(60, GONE)] * 8, 5, None),
            ('GPU 92 C, not read, 84 C, not read, 81 C', k + [(60, 92)] * 2 + [(60, GONE)] * 5 + [(60, 84)] + [(60, GONE)] * 3 + [(60, 81)] * 2, 5, 15),
            ('the CPU fired it, the GPU read 92 C once, then nothing', k + [(90, 50), (90, 92)] + [(60, GONE)] * 6, 5, None),
            ('CPU 90 C, not read, 60 C', k + [(90, 50)] * 2 + [(GONE, 50)] * 5 + [(60, 50)] * 2, 5, 11),
            ('no temp at all, then only a cool CPU', k + [(60, 92)] * 2 + [(GONE, GONE)] * 3 + [(60, GONE)] * 6, 5, None),
            ('the CPU fired it, a GPU of 84 C is lost, the CPU cools down', k + [(86, 84)] * 2 + [(50, GONE)] * 6, 5, 7),
            ('one spike of 92 C with every reading there', k + [(60, 92)] + [(60, 50)] * 5, None, None)):
        for kind in ('lap', 'pc'):
            s = Sim(mk.exe, rows, kind)
            f = list(range(fire, rel if rel is not None else len(rows))) if fire is not None else []
            # the per-header line tells the ceiling per fan: judged by the speeds
            full = {'fan': 5000}.get('fan') if kind == 'lap' else 100
            ok(s.good and all(v[i] == full for v in s.s.values() for i in f) and ('ceiling: released' in s.out) == (rel is not None and fire is not None) and s.auto['ceiling']['active'] == (fire is not None and rel is None),
               'ceiling (%s): %s: %s' % (kind, what, 'never on' if fire is None else 'held to the end' if rel is None else 'let go at poll %d only' % rel))
            if fire and rel is None:
                ok(re.fullmatch(r'no GPU temp since \d\d:\d\d:\d\d, last read 92\.0 C \(limit 87 C\): held until it reads under 82 C', s.auto['ceiling']['why']) is not None and s.out.count('ceiling: still on, ') >= 1, '    status and log say why: %s' % s.auto['ceiling']['why'])


@test
def walk_stays_with_its_profile(mk):
    """the target of Balanced goes up at poll 10; Quiet runs from poll 25; Balanced again from poll 60"""
    prof = lambda t: {'Balanced': {'cpuTargetC': t, 'learnDownPct': 30}, 'Quiet': {'cpuTargetC': 80, 'learnDownPct': 30}}
    fans = ('CPU Optional Fan', 'System Fan #1')
    learned = {'version': 1, 'resetAt': '', 'trims': {p: {f: -5 for f in fans} for p in prof(0)}, 'floors': {p: {f: -5 for f in fans} for p in prof(0)}, 'sens': {}, 'tau': {},
               'targets': {p: {'CPU Optional Fan': {'cpu': t['cpuTargetC']}} for p, t in prof(70).items()}}
    hd = [{'match': 'CPU Optional Fan', 'role': 'radiator', 'source': ['cpu'], 'curve': [[40, 50], [60, 80], [80, 100]]}]
    run = lambda up, sw: Sim(mk.exe, [(68, 40)] * 90, 'pc', cfg={'profiles': prof(70), 'headers': hd}, files={'fan-learn.json': learned}, edits=[{'poll': 10, 'profiles': prof(80), 'headers': hd}] if up else [],
                             control=[{'poll': 0, 'json': {'learning': True}}] + ([{'poll': 25, 'json': {'pin': 'Quiet'}}, {'poll': 60, 'json': {'pin': None}}] if sw else []))
    walks = lambda s: [(x[0], x[1]) for x in re.findall(r'(\d\d:\d\d:\d\d) learn: CPU Optional Fan \((\w+)\): [\d.]+ C under the raised target', s.out)]
    a, b, c = run(True, False), run(True, True), run(False, True)
    ok(len(walks(a)) >= 4, 'a raised target: the fast walk down runs while its profile does (%d steps)' % len(walks(a)))
    ok(0 < len(walks(b)) < 3 and all(p == 'Balanced' and t < '08:01:16' for t, p in walks(b)), 'a profile switch stops it for good (steps: %s)' % walks(b))
    q = lambda s: (s.learn['trims']['Quiet']['CPU Optional Fan'], s.learn['floors']['Quiet']['CPU Optional Fan'])
    ok(q(b) == q(c) == (-5, -5) and b.s['CPU Optional Fan'][26:59] == c.s['CPU Optional Fan'][26:59], 'the other profile, its target unchanged, keeps its floor and its speed (trim, floor %s)' % (q(b),))


@test
def razer_safety(mk):
    pc = mk({'backend': 'razer', 'perHeader': False, 'verifyEveryLoops': 3}, {'FANCURVE_TEST_RAZERMS': '3000', 'FANCURVE_TEST_SAFETYMS': '3000', 'FANCURVE_TEST_HANGMS': '9000'})
    cli = os.path.join(pc.dir, 'razer-cli.ps1')
    open(cli, 'w').write(RAZER)
    json.dump(dict(json.load(open(pc.cfg)), razerCli=cli), open(pc.cfg, 'w'))
    has = lambda n: os.path.exists(os.path.join(pc.dir, n))
    rpm = lambda: open(os.path.join(pc.dir, 'rpm')).read() if has('rpm') else ''
    hung = lambda: noted(pc.dir, '.pid')
    pc.start()
    ok(pc.until(rpm, 40) is not None and int(rpm()) < 5000, 'razer: a normal speed first (%s)' % rpm())
    open(os.path.join(pc.dir, 'hang'), 'w').close()
    pc.set(cpu={'name': 'Fake CPU', 'temps': {'Core (Tctl/Tdie)': 95}})
    most = [0]

    def one():
        most[0] = max(most[0], sum(running(p) for _, p in hung()))
        return len(hung()) >= 7
    pc.until(one, 80)
    t = [x[0] for x in hung()]
    gap = max([b - a for a, b in zip(t[1:], t[2:])] or [99])
    ok(len(t) >= 7 and gap < 8 and most[0] <= 1, 'razer-cli hangs at 95 C: the write for the ceiling is tried at every poll (%d tries, longest gap %.1f s), at most %d at once' % (len(t), gap, most[0]))
    ok('a faster fan does not wait: tried again at the next poll' in pc.log(), 'razer-cli hangs at 95 C: the log says it goes on trying')
    os.remove(os.path.join(pc.dir, 'hang'))
    s = pc.until(lambda: rpm() == '5000', 20)
    ok(s is not None and s < 12, 'razer-cli answers again: 5000 rpm at the next poll (%.1f s), not after the pause' % (s or 99))
    # the state of the fan cannot be read: the ceiling is written all the same
    open(os.path.join(pc.dir, 'noread'), 'w').close()
    open(os.path.join(pc.dir, 'rpm'), 'w').write('3000')
    s = pc.until(lambda: rpm() == '5000', 20)
    time.sleep(4)
    ok(s is not None and rpm() == '5000', 'the fan state cannot be read at 95 C: 5000 rpm is written and stays, never the fallback of 4000')
    os.remove(os.path.join(pc.dir, 'noread'))
    pc.loop()
    open(os.path.join(pc.dir, 'fan-curve.stop'), 'w').close()
    ok(pc.until(lambda: not pc.left(), 20) is not None and not has('rpm'), 'razer: stopped, the fan in auto, nothing left')


@test
def razer_state_unread(mk):
    """every poll checks the state of the fan and cannot read it: a rising curve is written all the same, at once"""
    pc = mk({'backend': 'razer', 'perHeader': False, 'verifyEveryLoops': 1}, {'FANCURVE_TEST_HANGMS': '15000'})
    cli = os.path.join(pc.dir, 'razer-cli.ps1')
    open(cli, 'w').write(RAZER)
    json.dump(dict(json.load(open(pc.cfg)), razerCli=cli), open(pc.cfg, 'w'))
    p = os.path.join(pc.dir, 'rpm')
    rpm = lambda: int((open(p).read() if os.path.exists(p) else '') or 0)
    pc.start()
    pc.until(lambda: 0 < rpm() < 4000, 40)
    open(os.path.join(pc.dir, 'noread'), 'w').close()
    pc.set(cpu={'name': 'Fake CPU', 'temps': {'Core (Tctl/Tdie)': 79}})
    ok(pc.until(lambda: rpm() >= 4000, 30) is not None and not re.search(r'(?m)^\S+ \S+ (fallback|ceiling)', pc.log()), 'razer, the state cannot be read, 79 C: the higher speed goes out at once (%d rpm), not as a fallback after 3 errors' % rpm())
    os.remove(os.path.join(pc.dir, 'noread'))
    pc.loop()
    open(os.path.join(pc.dir, 'fan-curve.stop'), 'w').close()
    ok(pc.until(lambda: not pc.left(), 20) is not None and not os.path.exists(p), 'razer, state unread: stopped, the fan in auto')


NV = r"""Add-Type -OutputAssembly '%s' -OutputType ConsoleApplication -TypeDefinition 'using System; using System.IO; class P { static int Main() { string d = AppDomain.CurrentDomain.BaseDirectory, m = File.ReadAllText(Path.Combine(d, "nv.txt")).Trim();
if (m == "hang") { File.WriteAllText(Path.Combine(d, System.Diagnostics.Process.GetCurrentProcess().Id + ".nv"), ""); System.Threading.Thread.Sleep(600000); } if (m == "fail") { Console.WriteLine("NVIDIA-SMI has failed"); return 9; } Console.WriteLine(m == "junk" ? "[N/A]" : m); return 0; } }'"""


@test
def unread_gpu_holds(mk):
    pc = mk(env={'FANCURVE_TEST_NVMS': '3000', 'FANCURVE_TEST_HANGMS': '9000'})
    subprocess.run(['powershell.exe', '-NoProfile', '-Command', NV % os.path.join(pc.hw, 'nvidia-smi.exe')], creationflags=0x08000000, timeout=60)
    pc.set(gpu={'name': 'Fake GPU', 'temps': {}})

    def nv(m):
        for _ in range(50):
            try:
                open(os.path.join(pc.hw, 'nv.txt'), 'w').write(m)
                return
            except OSError:
                time.sleep(0.05)
    why = lambda: (rd(os.path.join(pc.dir, 'fan-auto.json')).get('ceiling') or {}).get('why', '')
    full = lambda: pc.ctl()[:2] == ['soft 100', 'soft 100']
    nv('50')
    pc.start()
    pc.driven()
    ok(not full(), 'nvidia-smi reads 50 C: a normal speed')
    for m in ('fail', 'junk', 'hang'):
        nv('92')
        ok(pc.until(lambda: full() and re.search('at or over', why()), 40) is not None, 'nvidia-smi reads 92 C: both fans at 100%')
        nv(m)
        low = []
        t = pc.until(lambda: low.append(pc.ctl()) if not full() else why().startswith('no GPU temp since'), 40)
        low += [] if pc.until(lambda: not full(), 6) is None else [pc.ctl()]
        ok(t is not None and not low and 'last read 92.0 C (limit 87 C): held until it reads under 82 C' in why(), 'nvidia-smi, %s: 100%% holds, the status says why: %s' % ({'fail': 'exit code 9', 'junk': 'no number', 'hang': 'no answer'}[m], why()))
    ok(pc.log().count('ceiling: still on, no GPU temp since') == 3 and pc.log().count('nvidia-smi failed with exit code 9') == 1 and 'nvidia-smi did not answer in 3 s' in pc.log(), 'the log says it once each time, and what nvidia-smi did')
    # the loop itself breaks now: the new one goes on with the ceiling, not with "a GPU that never read"
    a = pc.loop()
    n = pc.log().count('ceiling: still on after the restart')
    kill(a)
    ok(pc.until(lambda: pc.log().count('ceiling: still on after the restart') > n and full(), 15) is not None, 'the loop is ended meanwhile: the next one starts at 100% and says why')
    ok(pc.until(lambda: not full(), 5) is None, 'and holds it while the GPU is not read')
    # the same for the restart Save makes
    stop = lambda w: (open(os.path.join(pc.dir, 's.tmp'), 'w').write(w), os.replace(os.path.join(pc.dir, 's.tmp'), os.path.join(pc.dir, 'fan-curve.stop')))
    time.sleep(2)
    stop('restart')
    pc.until(lambda: not pc.left(), 6)
    pc.start()
    ok(pc.until(full, 20) is not None and pc.until(lambda: not full(), 5) is None and why().startswith('no GPU temp since'), 'the whole task is restarted by Save: still 100%% (%s)' % why())
    lost = lambda: ' | '.join(r['text'] for r in rd(os.path.join(pc.dir, 'fan-auto.json')).get('lost') or [])
    note = lambda: next((h['note'] for h in rd(os.path.join(pc.dir, 'fan-status.json')).get('headers') or [] if h['name'] == 'System Fan #1'), '')
    ok(re.fullmatch(LOST % ('GPU temp', '92.0 C'), lost()) and lost() in note(), 'the status names it: %s' % lost())
    time.sleep(2)
    stop('stop')
    pc.until(lambda: not pc.left(), 6)
    pc.start()
    ok(pc.driven() is not None and not full() and pc.until(full, 5) is None and not lost(), 'Turn off and on ends it')
    nv('92')
    ok(pc.until(full, 60) is not None, 'and the next reading of 92 C counts again')
    nv('60')
    ok(pc.until(lambda: not full() and 'ceiling: released' in pc.log(), 60) is not None, 'a real reading of 60 C ends it')
    pc.loop()
    open(os.path.join(pc.dir, 'fan-curve.stop'), 'w').close()
    ok(pc.until(lambda: not pc.left(), 6) is not None and pc.ctl() == Pc.AUTO, 'stopped, every header at the board')
    ids = noted(pc.hw, '.nv')
    ok(ids and not [p for _, p in ids if running(p)], 'no nvidia-smi is left (%d hung)' % len(ids))


@test
def two_gpus(mk):
    """nvidia-smi names two GPUs; the driver library reads neither any more. Only a cool answer for both ends the ceiling"""
    pc = mk(env={'FANCURVE_TEST_NVMS': '3000', 'FANCURVE_TEST_HANGMS': '9000'})
    subprocess.run(['powershell.exe', '-NoProfile', '-Command', NV % os.path.join(pc.hw, 'nvidia-smi.exe')], creationflags=0x08000000, timeout=60)
    full = lambda: pc.ctl()[:2] == ['soft 100', 'soft 100']

    def nv(t):
        for _ in range(50):
            try:
                open(os.path.join(pc.hw, 'nv.txt'), 'w').write(t)
                return
            except OSError:
                time.sleep(0.05)
    nv('50\n92')
    pc.set(gpu={'name': 'Fake GPU', 'temps': {'GPU Core': 92}})
    pc.start()
    ok(pc.until(full, 15) is not None, 'two GPUs, one at 92 C: both fans at 100%')
    pc.set(gpu={'name': 'Fake GPU', 'temps': {}})
    for t, what in (('50\n92', 'nvidia-smi says 50 and 92'), ('50\n[N/A]', 'then 50 and no number'), ('50', 'then one line only')):
        nv(t)
        ok(pc.until(lambda: not full(), 6) is None, 'two GPUs, %s: 100%% holds' % what)
    nv('50\n60')
    ok(pc.until(lambda: not full(), 20) is not None, 'two GPUs, 50 and 60: released')


def cooling(mk, **pc_):
    """a PC with its gauges in reach: (pc, set, full, why, lost, percent of System Fan #1)"""
    pc = mk({'headers': pc_.pop('headers')} if 'headers' in pc_ else None, {'FANCURVE_TEST_NVMS': '6000', 'FANCURVE_TEST_HANGMS': '15000'})
    pc.set(**pc_)
    a = lambda: rd(os.path.join(pc.dir, 'fan-auto.json'))
    return (pc, lambda: pc.ctl()[:2] == ['soft 100', 'soft 100'], lambda: (a().get('ceiling') or {}).get('why', ''), lambda: ' | '.join(r['text'] for r in a().get('lost') or []),
            lambda: float(pc.ctl()[1].split()[1]) if pc.ctl()[1].startswith('soft') else -1)


GPU = lambda name, t: {'name': name, 'temps': {} if t is None else {'GPU Core': t}}


@test
def every_gpu_by_itself(mk):
    """the GPU that caused the ceiling holds it while it is lost, and ends it with a real reading, whatever the others do"""
    def one(case):
        what, steps = case
        amd, nv = (lambda t: {'gpuAmd': GPU('Radeon', t)}), (lambda t: {'gpu': GPU('GeForce', t)})
        pc, full, why, lost, _ = cooling(mk, **dict(amd(45), **nv(45), **({'gpu2': GPU('GeForce', 45)} if 'gone2' in steps[0][0] else {})))
        smi = os.path.join(pc.hw, 'nv.txt')
        subprocess.run(['powershell.exe', '-NoProfile', '-Command', NV % os.path.join(pc.hw, 'nvidia-smi.exe')], creationflags=0x08000000, timeout=60)
        open(smi, 'w').write('[N/A]')
        pc.start()
        pc.driven()
        got = []
        for act, want in steps:
            for k, v in act.items():
                if k == 'smi':
                    for _ in range(50):
                        try:
                            open(smi, 'w').write(v)
                            break
                        except OSError:
                            time.sleep(0.05)
                elif k == 'kill':
                    kill(pc.loop())
                    time.sleep(3)
                elif k == 'gone2':
                    pc.set(gpu2=GPU('GeForce', v))
                else:
                    pc.set(**(amd if k == 'amd' else nv)(v))
            if want is None:
                time.sleep(2.5)
                continue
            t = pc.until(lambda: full() == want, 60)
            # held is held for a while, not for a moment
            good = t is not None and (not want or pc.until(lambda: not full() and (time.sleep(0.3) or not full()), 5) is None)
            got.append('%s: %s%s' % (act, '100%' if full() else 'curve', '' if good else ' WRONG'))
            if 'named' in what and want:
                got[-1] += '' if re.search(r'GPU \((Radeon|GeForce)\) temp not read since', lost()) else ' NOT NAMED (%s)' % lost()
        return what, not any('WRONG' in g or 'NAMED' in g for g in got), '; '.join(got)
    cases = [
        ('A of 92 C lost, B reads 50 C, named', [({'amd': 92}, None), ({'amd': None, 'nv': 50, 'smi': '50'}, True), ({'amd': 60}, False)]),
        ('A of 60 C lost, B 92 C then 50 C', [({'amd': 60}, None), ({'amd': None}, None), ({'nv': 92}, True), ({'nv': 50}, False)]),
        ('A of 84 C lost (over the line, never the cause), B 92 C then 50 C', [({'amd': 84}, None), ({'amd': None}, None), ({'nv': 92}, True), ({'nv': 50}, False)]),
        ('both over, A lost, B cool: A has to read', [({'amd': 92, 'nv': 93}, True), ({'amd': None, 'nv': 50}, True), ({'amd': 50}, False)]),
        ('NVIDIA 92 C lost, nvidia-smi 45 and 92, then 45 only, then 45 and 50', [({'nv': 92}, True), ({'nv': None, 'smi': '45, GPU-a\n92, GPU-b'}, True), ({'smi': '45, GPU-a'}, True), ({'smi': '45, GPU-a\n50, GPU-b'}, False)]),
        ('two NVIDIA, the hot one lost, nvidia-smi names one, then both cool', [({'gone2': 45, 'nv': 92}, True), ({'nv': None, 'smi': '45, GPU-a'}, True), ({'smi': '45, GPU-a\n50, GPU-b'}, False)]),
        ('A of 92 C lost, the loop ended meanwhile, B 50 C', [({'amd': 92}, True), ({'amd': None, 'nv': 50}, True), ({'kill': 1}, True), ({'amd': 50}, False)]),
    ]
    # one GPU, two sensors: its memory temp never answers for the core temp
    pc, full, why, lost, _ = cooling(mk, gpu={'name': 'Fake GPU', 'temps': {'GPU Core': 92, 'GPU Memory': 50}})
    pc.start()
    pc.until(full, 20)
    pc.set(gpu={'name': 'Fake GPU', 'temps': {'GPU Memory': 50}})
    ok(full() and pc.until(lambda: not full(), 7) is None and 'GPU temp not read since' in lost(), 'GPUs: the core temp of 92 C lost, the memory reads 50 C: 100% holds')
    from concurrent.futures import ThreadPoolExecutor
    with ThreadPoolExecutor(3) as ex:
        for what, good, t in ex.map(one, cases):
            ok(good, 'GPUs: %s (%s)' % (what, t))


@test
def a_source_keeps_its_sensor(mk):
    """a source name never moves on to another sensor when its own is lost"""
    hd = [{'match': 'CPU Fan', 'role': 'radiator', 'source': ['cpu']}, {'match': 'System Fan #1', 'role': 'case', 'source': ['board']}]
    both = [{'match': 'CPU Fan', 'role': 'radiator', 'source': ['cpu']}, {'match': 'System Fan #1', 'role': 'case', 'source': ['cpu', 'board']}]
    board = lambda s, p=35: {'board': {'temps': {'PCH': p, 'System': s}}}
    for h, what in ((hd, 'board alone'), (both, 'cpu and board')):
        pc, full, why, lost, pct = cooling(mk, headers=h, **board(70))
        pc.start()
        ok(pc.until(lambda: pct() >= 70, 40) is not None, 'source %s, System 70 C: %g%%' % (what, pct()))
        time.sleep(2)
        was = pct()
        pc.set(**board(None))
        low = []
        pc.until(lambda: pct() >= 0 and low.append(pct()), 7)
        ok(low and min(low) >= was, 'source %s, System lost, PCH 35 C reads: never under %g%% (%g)' % (what, was, min(low or [-1])))
        ok(re.search('board temp not read since', lost()) is not None, '    named: %s' % lost())
        kill(pc.loop())
        ok(pc.until(lambda: pct() >= was, 40) is not None and pc.until(lambda: 0 <= pct() < was, 4) is None, '    the loop ended meanwhile: the same')
        pc.set(**board(40))
        ok(pc.until(lambda: 0 <= pct() < was, 40) is not None and not lost(), '    System reads 40 C again: the curve')
    # the CPU: Core Max stands in for a package temp that never was there, not for one that is lost
    cpu = lambda p, c: {'cpu': {'name': 'Fake CPU', 'temps': dict({'Core Max': c}, **({'CPU Package': p} if p else {}))}}
    pc, full, why, lost, pct = cooling(mk, **cpu(None, 60))
    pc.start()
    ok(pc.driven() is not None and not lost(), 'Core Max alone is the CPU temp')
    pc.set(**cpu(76, 70))
    f = lambda: float(pc.ctl()[0].split()[1]) if pc.ctl()[0].startswith('soft') else -1
    pc.until(lambda: f() >= 80, 15)
    time.sleep(2)
    was = f()
    pc.set(**cpu(None, 35))
    low = []
    pc.until(lambda: f() >= 0 and low.append(f()), 7)
    ok(low and min(low) >= was and 'CPU (package) temp not read since' in lost(), 'the package temp of 76 C is lost, Core Max 35 C: never under %g%% (%g): %s' % (was, min(low or [-1]), lost()))
    pc.set(**cpu(92, 90))
    pc.until(full, 40)
    pc.set(**cpu(None, 50))
    ok(pc.until(lambda: not full(), 7) is None, 'the package temp of 92 C is lost, Core Max 50 C: 100% holds')
    pc.set(**cpu(60, 50))
    ok(pc.until(lambda: not full(), 40) is not None, 'the package reads 60 C: released')


@test
def a_late_sensor_takes_over(mk):
    """the sensor a name asks for has no value in the first polls: it takes over once it reads, and stays the one from then on"""
    hd = [{'match': 'CPU Fan', 'role': 'radiator', 'source': ['cpu']}, {'match': 'System Fan #1', 'role': 'case', 'source': ['cpu', 'board']}]
    board = lambda **k: {'board': {'temps': k}}
    for name, first, late, gone in (('System', dict(PCH=35, System=None), dict(PCH=35, System=70), dict(PCH=35, System=None)), ('the first of the board', dict(VRM=None, PCH=35), dict(VRM=70, PCH=35), dict(VRM=None, PCH=35))):
        pc, full, why, lost, pct = cooling(mk, headers=hd, **board(**first))
        pc.set(cpu={'name': 'Fake CPU', 'temps': {'Core (Tctl/Tdie)': 45}})
        pc.start()
        pc.until(lambda: pct() > 0, 40)
        time.sleep(3)
        was = pct()
        pc.set(**board(**late))
        ok(pc.until(lambda: pct() >= 70, 40) is not None and was < 60 and not lost(), 'board: %s reads late: %g%% -> %g%%' % (name, was, pct()))
        time.sleep(2)
        was = pct()
        pc.set(**board(**gone))
        ok(pc.until(lambda: 0 <= pct() < was, 6) is None and 'board temp not read' in lost(), '    then lost: %g%% stays, named' % was)
        if name == 'System':
            pc.set(**board(PCH=88, System=None))
            ok(pc.until(lambda: pct() > was, 40) is not None, '    another board sensor gets hotter than its last value: that counts (%g%%)' % pct())
    pc, full, why, lost, _ = cooling(mk, gpu={'name': 'Fake GPU', 'temps': {'GPU Memory': 50}})
    pc.start()
    pc.driven()
    time.sleep(2)
    for t, want, what in (({'GPU Core': 92, 'GPU Memory': 50}, True, 'the core reads 92 C late'), ({'GPU Memory': 50}, True, 'then the core is lost'), ({'GPU Core': 50, 'GPU Memory': 50}, False, 'the core reads 50 C'),
                          ({'GPU Memory': 50}, False, 'lost again, cool'), ({'GPU Memory': 95}, True, 'the memory reads 95 C meanwhile'), ({}, True, 'then nothing reads'), ({'GPU Core': 50, 'GPU Memory': 60}, False, 'the core reads 50 C')):
        pc.set(gpu={'name': 'Fake GPU', 'temps': t})
        good = pc.until(lambda: full() == want, 60) is not None
        ok(good and pc.until(lambda: full() != want and (time.sleep(0.3) or full() != want), 5) is None, 'GPU: %s: %s (%s)' % (what, '100%' if want else 'the curve', why() or 'no ceiling'))
    pc = mk({'autoProfile': {'enabled': True, 'everySec': 1, 'loadSec': 1, 'holdSec': 2, 'rules': [{'profile': 'Game', 'gpuLoadPct': 80}]}})
    g = lambda a, b: {'gpu': {'name': 'GeForce A', 'temps': {'GPU Core': 50}, 'load': {} if a is None else {'GPU Core': a}}, 'gpu2': {'name': 'GeForce B', 'temps': {'GPU Core': 50}, 'load': {} if b is None else {'GPU Core': b}}}
    prof = lambda: rd(os.path.join(pc.dir, 'fan-auto.json')).get('profile')
    pc.set(**g(None, 5))
    pc.start()
    pc.driven()
    time.sleep(2)
    for a, b, want, what in ((95, 5, 'Game', 'the first reads 95% late'), (None, 5, 'Game', 'then it is lost'), (5, 95, 'Balanced', 'it reads 5%, the second 95% (as in 1.x the first counts)'), (None, 5, 'Balanced', 'lost again at 5%'), (None, 95, 'Game', 'the second reads 95% meanwhile')):
        pc.set(**g(a, b))
        ok(pc.until(lambda: prof() == want, 40) is not None and pc.until(lambda: prof() not in (want, None), 5) is None, 'GPU load: %s: %s' % (what, want))


@test
def taken_back_and_hung_once(mk):
    """another tool puts the fan back to auto under the ceiling, and the write that takes it back hangs once"""
    pc = mk({'backend': 'razer', 'perHeader': False, 'verifyEveryLoops': 12}, {'FANCURVE_TEST_RAZERMS': '4000', 'FANCURVE_TEST_HANGMS': '12000', 'FANCURVE_TEST_BATTERY': '1'})
    cli = os.path.join(pc.dir, 'razer-cli.ps1')
    # hangs in the next write only
    open(cli, 'w').write(RAZER.replace('if (Test-Path "$d\\hang")', 'if ($l -match "fan manual|fan rpm" -and (Test-Path "$d\\once")) { Remove-Item "$d\\once"; [IO.File]::WriteAllText("$d\\hung", ""); Start-Sleep 600 }\nif (Test-Path "$d\\hang")'))
    json.dump(dict(json.load(open(pc.cfg)), razerCli=cli), open(pc.cfg, 'w'))
    pc.set(cpu={'name': 'Fake CPU', 'temps': {'Core (Tctl/Tdie)': 95}})
    f = lambda n: os.path.join(pc.dir, n)
    rpm = lambda: open(f('rpm')).read() if os.path.exists(f('rpm')) else ''
    pc.start()
    ok(pc.until(lambda: rpm() == '5000', 40) is not None, 'razer at 95 C: 5000 rpm')
    time.sleep(1)
    open(f('once'), 'w').close()
    os.remove(f('rpm'))
    t = pc.until(lambda: os.path.exists(f('hung')), 60)
    s = pc.until(lambda: rpm() == '5000', 60)
    n = len(re.findall('did not answer in', pc.log()))
    ok(t is not None and s is not None and (s < 11 or n > 1), 'taken back to auto, the write hangs once: 5000 rpm again %.1f s after (12 polls to the next check; %d hung)' % (s or 99, n))
    pc.loop()
    open(f('fan-curve.stop'), 'w').close()
    pc.until(lambda: not pc.left(), 20)


@test
def hangs_everywhere(mk):
    """a driver call that hangs in every program, the watcher's included: the hand-back must not read a sensor"""
    pc = mk(env={'FANCURVE_WORKER': '1'})
    pc.start()
    pc.driven()
    pc.loop()
    pc.set(hang=True)
    handed_back(pc, 10, 'a sensor hangs in every program')
    pc = mk({'perHeader': False}, {'FANCURVE_TEST_BATTERY': '1'})
    pc.start('-Calibrate')
    ok(pc.driven() is not None, 'calibrate: runs under a watcher too')
    pc.loop()
    pc.set(hang=True)
    handed_back(pc, 15, 'calibrate, a sensor hangs')
    ok(pc.p.wait(10) == 3 and not pc.left(), 'calibrate, a sensor hangs: exit 3, nothing left')


@test
def ends_with_its_owner(mk):
    """every mode the watcher starts, free or stuck in a driver call, watcher ended by its handle: gone, the fans safe"""
    for mode, cfg, env in (('', {}, {}), ('-Calibrate', {'perHeader': False, 'calibrateHoldSec': 6}, {'FANCURVE_TEST_BATTERY': '1'})):
        for stuck in (False, True):
            pc = mk(cfg, env)
            pc.start(*([mode] if mode else []))
            pc.driven()
            if mode:
                pc.until(lambda: pc.ctl()[0] not in ('soft 100', '?'), 12)
            pc.left()
            if stuck:
                pc.set(hang=True)
                time.sleep(1.2)
            kill(pc.p.pid)
            t = pc.until(lambda: not pc.left() and pc.ctl() == Pc.AUTO, 8)
            ok(t is not None, '%s%s: its watcher ended: gone with it, every header at the board (%s)' % (mode or 'the loop', ', stuck in a driver call' if stuck else '', '%.1f s' % t if t else '%d left, %s' % (len(pc.left()), ' '.join(pc.ctl()))))


@test
def razer_on_record(mk):
    """a laptop fan this program drives, its state not readable: handed back or driven on, whatever ended and whatever the
    config says by then"""
    def one(a):
        pref, how, later = a
        pc = mk({'backend': pref, 'perHeader': False}, {'FANCURVE_TEST_HANGMS': '9000', 'FANCURVE_TEST_BATTERY': '1'})
        cli = os.path.join(pc.dir, 'razer-cli.ps1')
        open(cli, 'w').write(RAZER)
        json.dump(dict(json.load(open(pc.cfg)), razerCli=cli), open(pc.cfg, 'w'))
        pc.set(headers=[])
        f = os.path.join(pc.dir, 'rpm')

        def rpm():
            try:
                return int(open(f).read())
            except (OSError, ValueError):
                return 0 if not os.path.exists(f) else -1
        pc.start()
        if pc.until(lambda: rpm() > 0, 40) is None:
            return a, False, 'did not start'
        was = rpm()
        lp = pc.loop()
        open(os.path.join(pc.dir, 'noread'), 'w').close()
        pc.set(cpu={'name': 'Fake CPU', 'temps': {'Core (Tctl/Tdie)': 95}})
        if later:
            json.dump(dict(json.load(open(pc.cfg)), backend=later), open(pc.cfg, 'w'))
        if how != 'loop':
            kill(pc.p.pid)
        if how != 'watcher':
            kill(lp)
        if how == 'both':
            pc.until(lambda: not pc.left(), 5)
            ok_ = pc.run('-RestoreAuto').returncode == 0 and rpm() == 0
            pc.start()
            pc.until(lambda: ' cpu=95' in pc.log().split('restore-auto')[-1], 40)
        else:
            ok_ = pc.until(lambda: rpm() in (0, 5000), 20) is not None
        # and it is never left at the old speed afterwards
        t0 = time.time()
        while how == 'loop' and not later and time.time() - t0 < 40 and rpm() != 5000:
            time.sleep(0.1)
        end = rpm()
        pc.left()
        open(os.path.join(pc.dir, 'fan-curve.stop'), 'w').close()
        gone = pc.until(lambda: not pc.left(), 40) is not None
        return a, ok_ and gone and end in ((5000,) if how == 'loop' and not later else (0, 5000)) and rpm() == 0 and (how == 'loop' or 'razer' not in rd(os.path.join(pc.dir, 'fan-defaults.json'))), 'before %d rpm, then %d, stopped %d' % (was, end, rpm())
    from concurrent.futures import ThreadPoolExecutor
    todo = [(p, h, '') for p in ('auto', 'razer') for h in ('loop', 'watcher', 'both')] + [('auto', 'loop', 'none'), ('auto', 'both', 'lhm')]
    with ThreadPoolExecutor(3) as ex:
        for (p, h, l), good, t in ex.map(one, todo):
            ok(good, 'razer, state not read, backend %s, %s ended%s: auto or 5000 rpm (%s)' % (p, h, ', the config says %s by then' % l if l else '', t))


@test
def single_curve_one_fails(mk):
    pc = mk({'perHeader': False}, {'FANCURVE_TEST_BATTERY': '1'})
    pc.start()
    pc.driven()
    pc.loop()
    pc.set(failSet=['CPU Fan'], cpu={'name': 'Fake CPU', 'temps': {'Core (Tctl/Tdie)': 95}})
    ok(pc.until(lambda: pc.ctl()[:2] == ['auto 40', 'soft 100'], 14) is not None and 'headers: CPU Fan: 3 errors in a row' in pc.log(), 'single curve, one header refuses at 95 C: the other one at 100%%, that one back at the board (%s)' % ' '.join(pc.ctl()))
    pc.set(failSet=[])
    ok(pc.until(lambda: pc.ctl()[:2] == ['soft 100', 'soft 100'], 4) is not None, 'single curve: it takes a write again: 100% at the next poll')
    open(os.path.join(pc.dir, 'fan-curve.stop'), 'w').close()
    handed_back(pc, 6, 'single curve, stopped')


@test
def one_header_fails(mk):
    pc = mk()
    pc.start()
    pc.driven()
    pc.set(failSet=['CPU Fan'], cpu={'name': 'Fake CPU', 'temps': {'Core (Tctl/Tdie)': 95}})
    ok(pc.until(lambda: pc.ctl()[1] == 'soft 100', 10) is not None, 'one header fails at 95 C: the other one runs at 100%')
    ok(pc.until(lambda: pc.ctl()[0] == 'auto 40', 8) is not None and 'headers: CPU Fan: 3 errors in a row' in pc.log(), 'one header fails at 95 C: it is back at the board and the log names it')
    ok(pc.until(lambda: pc.ctl()[1] != 'soft 100', 5) is None, 'one header fails at 95 C: the other one stays at 100%')
    pc.set(failSet=[])
    t = pc.until(lambda: pc.ctl()[0] == 'soft 100', 4)
    ok(t is not None, 'it takes a write again: 100%% at the next poll (%.1f s)' % (t or 99))


@test
def no_growth(mk):
    # the hang limit of the product: at the 3 s of the other tests a busy PC alone can end the loop that is measured here
    pc = mk(env={'FANCURVE_TEST_HANGMS': '10000'})
    # 6 starts and stops, then one long run: processes, handles, threads and memory stay where they were
    for _ in range(6):
        pc.start()
        pc.driven()
        pc.loop()
        open(os.path.join(pc.dir, 'fan-curve.stop'), 'w').close()
        pc.until(lambda: not pc.left(), 6)
    ok(not pc.left() and pc.ctl() == Pc.AUTO, 'growth: 6 starts and stops leave no process and every header at the board')
    pc.start()
    pc.driven()
    a = pc.loop()
    time.sleep(8)
    u, w = usage(a), usage(pc.p.pid)
    time.sleep(25)
    v, x = usage(a), usage(pc.p.pid)
    ok(v[2] <= u[2] + 1 and v[3] <= u[3] and x[2] <= w[2] + 1 and x[3] <= w[3], 'growth: 25 polls: loop handles %d -> %d, threads %d -> %d; watcher handles %d -> %d, threads %d -> %d' % (u[2], v[2], u[3], v[3], w[2], x[2], w[3], x[3]))
    ok(v[0] + x[0] < 15e6 and v[0] - u[0] < 300e3, 'memory: loop %.1f MB + watcher %.1f MB private (target under 15 MB together), change %.0f KB in 25 polls' % (v[0] / 1e6, x[0] / 1e6, (v[0] - u[0]) / 1e3))
    ok((v[4] - u[4] + x[4] - w[4]) / 25 < 0.01, 'cpu: %.2f%% of one core at 1 s polls (3 s is the default)' % ((v[4] - u[4] + x[4] - w[4]) / 25 * 100))


@test
def clock_set(mk):
    """the PC's clock is set back or forward by an hour while the loop runs: no wait of the loop gets longer"""
    cfg = {'profiles': {'Balanced': {'cpuTargetC': 70, 'gpuTargetC': 78, 'learnDownPct': 20}},
           'autoProfile': {'enabled': True, 'holdSec': 2, 'everySec': 2, 'loadSec': 2, 'rules': [{'profile': 'Game', 'gpuLoadPct': 80, 'processes': []}]}}
    names = ('CPU Fan', 'System Fan #1')
    learned = {'version': 1, 'resetAt': '', 'trims': {'Balanced': {n: -15 for n in names}}, 'floors': {}, 'sens': {}, 'tau': {},
               'targets': {'Balanced': {n: {'cpu': 70, 'gpu': 78, 'board': 55} for n in names}}}
    pcs = []
    for by in (0, -3600, 3600):
        f = os.path.join(tempfile.gettempdir(), 'fancurve-clock-%s' % uuid.uuid4().hex)
        open(f, 'w').write('0')
        pc = mk(cfg, {'FANCURVE_TEST_CLOCK': f})
        json.dump(learned, open(os.path.join(pc.dir, 'fan-learn.json'), 'w'))
        pc.start()
        pcs.append((by, f, pc))
    for by, f, pc in pcs:
        pc.driven()
    time.sleep(4)
    for by, f, pc in pcs:
        open(f, 'w').write(str(by))
    time.sleep(1)
    for by, f, pc in pcs:
        pc.set(cpu={'name': 'C', 'temps': {'Core (Tctl/Tdie)': 79}})
    for by, f, pc in pcs:
        ok(pc.until(lambda: 'trim back to 0' in pc.log(), 25) is not None, 'clock set by %+d s, then 79 C with a target of 70: the learned trim is gone in time' % by)
    for by, f, pc in pcs:
        pc.set(gpu={'name': 'G', 'temps': {'GPU Core': 60}, 'load': {'GPU Core': 95}})
    for by, f, pc in pcs:
        ok(pc.until(lambda: ' -> Game' in pc.log(), 10) is not None, 'clock set by %+d s, then GPU load 95%%: Game in time' % by)
    for by, f, pc in pcs:
        os.remove(f)


@test
def clock_log(mk):
    """the PC's clock is set back by an hour: the thermal log goes on being written"""
    f = os.path.join(tempfile.gettempdir(), 'fancurve-clock-%s' % uuid.uuid4().hex)
    open(f, 'w').write('0')
    pc = mk({'thermalLogEverySec': 5}, {'FANCURVE_TEST_CLOCK': f})
    pc.start()
    pc.driven()
    csv = os.path.join(pc.dir, 'thermal-log.csv')
    size = lambda: os.path.getsize(csv) if os.path.exists(csv) else 0
    ok(pc.until(size, 10) is not None, 'the thermal log is written')
    time.sleep(8)
    open(f, 'w').write('-3600')
    time.sleep(1.5)
    n = size()
    ok(pc.until(lambda: size() > n, 12) is not None, 'clock set back by an hour: the thermal log gets its next row in time')
    os.remove(f)


@test
def second_instance(mk):
    pc = mk()
    pc.start()
    pc.driven()
    pc.loop()
    r = pc.run()
    ok(r.returncode == 0 and 'another instance runs' in r.stdout, 'a second start leaves the first alone')
    ok(pc.run('-RestoreAuto').returncode == 4 and pc.ctl()[0].startswith('soft'), '-RestoreAuto while the loop runs: exit 4, nothing changed')


@test
def busiest_programs(mk):
    pc = mk({'cpuWatch': {'tempC': 1, 'loadPct': 1, 'cooldownSec': 1, 'top': 3}})
    pc.start()
    f = os.path.join(pc.dir, 'cpu-watch.log')
    ok(pc.until(lambda: os.path.exists(f) and ' top: ' in open(f).read(), 8) is not None, 'busiest programs: cpu-watch.log is next to the config, where the window reads it')
    ok(not os.path.exists(os.path.join(os.path.dirname(os.path.abspath(pc.exe)), 'cpu-watch.log')), 'busiest programs: none next to the program')
    pc.loop()
    open(os.path.join(pc.dir, 'fan-curve.stop'), 'w').close()
    ok(pc.until(lambda: not pc.left(), 6) is not None, 'busiest programs: stopped, nothing left')


@test
def bad_config(mk):
    pc = mk()
    good = open(pc.cfg).read()
    open(pc.cfg, 'w').write('{"curve": [')
    pc.start()
    ok(pc.until(lambda: 'started again in' in pc.log(), 6) is not None and not os.path.exists(os.path.join(pc.hw, '0.ctl')), 'broken config at start: no fan is touched, tried again after a pause')
    open(pc.cfg, 'w').write(good)
    ok(pc.driven() is not None, 'broken config fixed: the loop comes up by itself')


THINK = {'maker': 'LENOVO', 'version': 'ThinkPad X1 Carbon Gen 11', 'gpu': None, 'headers': [], 'ec': {'auto': 5373, 'regs': {'78': 74}}, 'cpu': {'name': 'Fake CPU', 'temps': {'CPU Package': 64}, 'power': {'CPU Package': 12}, 'load': {'CPU Total': 20}}}


class Think:
    """a simulated ThinkPad: its fan register is a file that outlives the program, every byte sent to the chip is in ec.log"""

    def __init__(self, mk, cfg=None, env=None, **pc):
        self.pc = p = mk(dict({'backend': 'auto', 'perHeader': False, 'rampDownEnabled': False, 'hysteresisHoldSec': 0, 'curve': [[50, 2600], [60, 3000], [68, 3500], [74, 4000], [80, 5000]]}, **(cfg or {})), dict({'FANCURVE_TEST_BATTERY': '1'}, **(env or {})))
        p.set(**dict(THINK, **pc))

    def file(self, n):
        for _ in range(50):
            try:
                t = open(os.path.join(self.pc.hw, n)).read()
                if t:
                    return t
            except OSError:
                pass
            if n == 'ec.log' and not os.path.exists(os.path.join(self.pc.hw, n)):
                return ''
            time.sleep(0.01)
        return ''

    def reg(self, v=None):
        if v is not None:
            open(os.path.join(self.pc.hw, 'ec.2f'), 'w').write(v)
        return self.file('ec.2f')

    def temp(self, t):
        self.pc.set(cpu=dict(THINK['cpu'], temps={'CPU Package': t} if t else {}), ec=dict(THINK['ec'], regs={'78': 128} if t is None else {'78': int(t)}))

    def writes(self):
        """[(register, value, the old state was on record)]"""
        return [tuple(x.split()[2:5]) for x in self.file('ec.log').splitlines() if ' write ' in x]

    def clean(self, what):
        w = self.writes()
        good = {'01', '02', '03', '04', '05', '06', '07', '80'}
        ok(all(r == '2f' and v in good and k == 'record=1' for r, v, k in w), '%s: only the fan register, only levels 1 to 7 and auto, always with the old state on record (%d writes)' % (what, len(w)))
        ok('drained' not in self.file('ec.log') and 'too early' not in self.file('ec.log'), '%s: no answer of Windows taken, no byte sent to a busy chip' % what)

    def now(self):
        return rd(os.path.join(self.pc.dir, 'fan-auto.json')).get('now') or {}

    def record(self):
        return rd(os.path.join(self.pc.dir, 'fan-defaults.json')).get('thinkpad')

    def driven(self, sec=12):
        return self.pc.until(lambda: self.reg() in ('01', '02', '03', '04', '05', '06', '07'), sec)

    def auto(self, sec, what):
        t = self.pc.until(lambda: self.reg() == '80', sec)
        return ok(t is not None, '%s: the fan is back with the firmware within %d s (%s)' % (what, sec, '%.1f s' % t if t is not None else self.reg()))

    def tell(self, msg, w=0, l=0):
        """what Windows sends to the hidden window of the loop"""
        u = ctypes.WinDLL('user32')
        pid, hit = self.pc.loop(), []

        def each(h, _):
            n, p = ctypes.create_unicode_buffer(64), W.DWORD()
            u.GetClassNameW(W.HWND(h), n, 64)
            u.GetWindowThreadProcessId(W.HWND(h), ctypes.byref(p))
            if n.value == 'AutoFanCurveSession' and p.value == pid:
                hit.append((h, u.IsWindowVisible(W.HWND(h))))
            return True
        u.EnumWindows(ctypes.WINFUNCTYPE(W.BOOL, W.HWND, W.LPARAM)(each), 0)
        if len(hit) == 1 and not hit[0][1]:
            u.SendMessageTimeoutW(W.HWND(hit[0][0]), msg, W.WPARAM(w), W.LPARAM(l), 0, 5000, None)
            return True
        return False

    def stop(self):
        self.pc.loop()
        open(os.path.join(self.pc.dir, 'fan-curve.stop'), 'w').close()
        return self.pc.until(lambda: not self.pc.left(), 12) is not None


@test
def thinkpad(mk):
    """found by itself, driven in levels, handed back when the loop is killed, hangs, loses its temperature, or stops"""
    t = Think(mk)
    pc = t.pc
    pc.start()
    ok(t.driven() is not None and 'fan backend: thinkpad (' in pc.log() and 'headers: off on the thinkpad backend' in pc.log(), 'thinkpad: found by auto and driven, level %s' % t.reg())
    ok(t.record() == '80', 'thinkpad: the firmware\'s state is on record')
    ok(pc.until(lambda: t.now().get('rpm') == 1300 + 600 * int(t.reg(), 16), 8) is not None and re.search(r'-> \d+ rpm fan=\d+ level=\d', pc.log()) is not None, 'thinkpad: the speed shown is the one the fan reports (%s)' % t.now().get('rpm'))
    a = t.reg()
    t.temp(82)
    ok(pc.until(lambda: t.reg() == '07', 12) is not None and a < '07', 'thinkpad: the top of the curve is level 7 (from %s)' % a)
    lp = pc.loop()
    kill(lp)
    t.auto(4, 'thinkpad, loop killed')
    ok(t.driven(12) is not None and pc.loop() not in (None, lp), 'thinkpad, loop killed: started again and driven')
    pc.set(hang=True)
    t.auto(8, 'thinkpad, loop hangs')
    pc.set(hang=False)
    ok(t.driven(14) is not None, 'thinkpad, loop hung: driven again')
    t.temp(None)
    t.auto(5, 'thinkpad, no temperature')
    ok(pc.until(lambda: re.search(r"ceiling: sensor loss: .*: the ThinkPad's firmware runs the fan", pc.log()) and ' level=auto' in pc.log() and t.now().get('rpm') == 5373, 5) is not None, 'thinkpad, no temperature: the log says who runs the fan, and its speed is shown')
    n = len(t.writes())
    time.sleep(3)
    ok(t.reg() == '80' and len(t.writes()) == n, 'thinkpad, no temperature: it stays there, written once')
    t.temp(64)
    ok(t.driven() is not None, 'thinkpad: the temperature is back, driven again')
    t.temp(97)
    t.auto(6, 'thinkpad at 97 C (the hard ceiling)')
    t.temp(64)
    ok(t.driven() is not None, 'thinkpad: cooled down, driven again')
    ok(t.stop() and t.reg() == '80' and t.record() is None and 'exit: fan back to auto (thinkpad)' in pc.log(), 'thinkpad: stopped, with the firmware, no record, no process left')
    t.clean('thinkpad')


@test
def thinkpad_measured_steps(mk):
    """thinkpadRpm: a speed asked for is a real one, up to 8000 rpm, and the slowest step that is fast enough is set"""
    real = {'minRpm': 3300, 'maxRpm': 7600, 'thinkpadRpm': [3300, 3850, 4660, 4970, 5370, 5870, 7600], 'curve': [[50, 3300], [60, 3800], [70, 4900], [80, 5300], [90, 7600]], 'boostEnabled': False}
    for name, cfg, want in (('measured', real, {50: '01', 60: '02', 70: '04', 80: '05'}), ('not measured', dict(real, thinkpadRpm=None), {50: '01', 60: '02', 70: '04', 80: '04'}), ('6 speeds only', dict(real, thinkpadRpm=[3300, 3850, 4660, 4970, 5370, 7600]), {80: '04'})):
        t = Think(mk, cfg)
        t.temp(50)
        t.pc.start()
        ok(t.driven() is not None, 'thinkpad, speeds %s: driven' % name)
        for c, lv in want.items():
            t.temp(c)
            ok(t.pc.until(lambda: t.reg() == lv, 15) is not None, 'thinkpad, speeds %s, %d C: step %s (%s)' % (name, c, lv, t.reg()))
        ok(('thinkpadRpm is not used' in t.pc.log()) == (name[0] == '6'), 'thinkpad, speeds %s: the log says when the list is not used' % name)
        ok(t.stop() and t.reg() == '80', 'thinkpad, speeds %s: stopped, with the firmware' % name)
        t.clean('thinkpad, speeds ' + name)


def thinkpad_sleep_and_sign_out(mk):
    for name, msg, w in [('sign-out', 0x16, 1), ('close', 0x10, 0)]:
        t = Think(mk, env={'FANCURVE_TEST_HANGMS': '9000'})
        pc = t.pc
        pc.start()
        t.driven()
        if msg == 0x16:
            ok(t.tell(0x218, 4), 'thinkpad: the loop has one window for the messages of Windows, never shown')
            ok(t.reg() == '80', 'thinkpad, sleep: with the firmware before the PC sleeps')
            n = len(t.writes())
            t.temp(82)
            time.sleep(3)
            ok(t.reg() == '80' and len(t.writes()) == n, 'thinkpad, sleep: no level is written until it wakes up')
            t.tell(0x218, 0x12)
            ok(pc.until(lambda: t.reg() == '07', 5) is not None and re.search(r'fan: sleep at .*\n(.*\n)*.*fan: awake again', pc.log()) is not None, 'thinkpad, awake: driven again, and the log has both')
            t.tell(0x11)
            t.tell(0x16, 0)
            time.sleep(1.5)
            ok(t.reg() == '07', 'thinkpad: a sign-out that was called off changes nothing')
        if msg == 0x16:
            # also while the loop is stuck in a driver call
            pc.set(hang=True)
            time.sleep(1.5)
            a = t.reg()
        t.tell(msg, w)
        if msg == 0x16:
            ok(a == '07' and t.reg() == '80', 'thinkpad, sign-out while the loop hangs: with the firmware all the same (%s -> %s)' % (a, t.reg()))
        ok(t.reg() == '80', 'thinkpad, %s: with the firmware before Windows goes on' % name)
        ok(pc.until(lambda: not pc.left(), 8) is not None and t.reg() == '80', 'thinkpad, %s: the programs end, none is started again' % name)
        if msg == 0x16:
            # the stuck loop could not clear its record: the next one does, with nothing to write
            pc.set(hang=False)
            n = len(t.writes())
            ok(t.record() == '80' and pc.run('-RestoreAuto').returncode == 0 and len(t.writes()) == n, 'thinkpad, %s: the record of the stuck loop goes with the next run, the fan is not written' % name)
        ok(t.record() is None, 'thinkpad, %s: no record left' % name)
        t.clean('thinkpad, ' + name)


@test
def thinkpad_taken(mk):
    """the firmware takes its fan back: set again; again and again, also with polls in between where it lets go: left to it"""
    for name, gap in [('at every poll', 0), ('on and off', 3)]:
        t = Think(mk)
        pc = t.pc
        pc.start()
        t.driven()
        time.sleep(1.5)
        k = 0
        for k in range(1, 9):
            t.reg('80')
            if not pc.until(lambda: 'left to it until' in pc.log() or t.reg() != '80', 20) or 'left to it until' in pc.log():
                break
            # not while the program reads its level back: that take is written over at once and does not count
            time.sleep(max(gap, 0.5))
        ok(k == 5, 'thinkpad, taken back %s: set again 4 times, then left to the firmware (%d)' % (name, k))
        n = len(t.writes())
        time.sleep(12 if gap else 3)
        said = pc.log().count("took the ThinkPad's fan back")
        ok(t.reg() == '80' and len(t.writes()) == n and said == 1 and t.record() is None, 'thinkpad, taken back %s: said once, not asked for again (%d)' % (name, said))
        ok(t.now().get('rpm') == 5373, 'thinkpad, taken back %s: its speed is still shown' % name)
        # another program has the fan now: no sleep, wake-up, stop or -RestoreAuto of ours writes over it
        t.reg('05')
        t.tell(0x218, 4)
        t.tell(0x218, 0x12)
        time.sleep(2)
        ok('driven again' not in pc.log() and t.stop() and pc.run('-RestoreAuto').returncode == 0 and t.reg() == '05' and len(t.writes()) == n, 'thinkpad, taken back %s: then slept, stopped and turned off, nothing written' % name)
        t.clean('thinkpad, taken back ' + name)
    # taken back so fast that no level is ever seen; and a record that cannot be written
    for name, stuck in [('at once', False), ('no record possible', True)]:
        t = Think(mk, ec=THINK['ec'] if stuck else dict(THINK['ec'], refuse=[1, 2, 3, 4, 5, 6, 7]))
        pc = t.pc
        if stuck:
            os.mkdir(os.path.join(pc.dir, 'fan-defaults.json'))
        pc.start()
        ok(pc.until(lambda: ' 5 times: left to it until' in pc.log(), 12) is not None, 'thinkpad, %s: left to the firmware after 5 polls' % name)
        time.sleep(2)
        n, l = len(t.writes()), len(pc.log().splitlines())
        time.sleep(4)
        ok(len(t.writes()) == n and (n > 0) != stuck and len(pc.log().splitlines()) - l <= 1 and pc.log().count('5 times: left') == 1, 'thinkpad, %s: said once, not asked for again, a quiet log (%d writes)' % (name, n))
        ok(t.now().get('rpm') == 5373 and t.now().get('cpu') == 64, 'thinkpad, %s: speed and temp are shown' % name)
        ok(t.stop() and t.reg() == '80', 'thinkpad, %s: stopped' % name)
    # no temperature from the start, a level of another program in the register: on record, then handed back
    for stuck in (False, True):
        t = Think(mk, cpu=dict(THINK['cpu'], temps={}), ec=dict(THINK['ec'], regs={'78': 128}))
        if stuck:
            os.mkdir(os.path.join(t.pc.dir, 'fan-defaults.json'))
        t.reg('03')
        t.pc.start()
        t.auto(8, 'thinkpad, no temperature from the start%s' % (', no record possible' if stuck else ''))
        ok(t.writes()[:1] == [('2f', '80', 'record=%d' % (not stuck))], 'thinkpad, no temperature from the start: the record comes first when there can be one')
        ok(t.stop() and t.reg() == '80', 'thinkpad, no temperature from the start: stopped')


@test
def thinkpad_only_there(mk):
    """found on a ThinkPad only; where it is not driven no register is written, and the speed and the temp are shown all the same"""
    todo = [('another Lenovo', {}, dict(version='IdeaPad 5 14'), []), ('another maker', {}, dict(maker='Dell Inc.'), []), ('another Lenovo, backend thinkpad', {'backend': 'thinkpad'}, dict(version='IdeaPad 5 14'), []),
            ('no module', {}, dict(ec={'absent': True}), []), ('backend none', {'backend': 'none'}, {}, []), ('backend razer', {'backend': 'razer'}, {}, []), ('-DryRun', {}, {}, ['-DryRun']), ('-Shadow', {}, {}, ['-Shadow']), ('a chip that reads as nothing', {}, dict(ec={'auto': 65535}), []),
            ('a model with its fan elsewhere', {}, dict(bios='R10ET55W (1.40 )', version='ThinkPad L390'), []), ('a model with its fan elsewhere, asked for', {'backend': 'thinkpad'}, dict(bios='R10ET55W (1.40 )', version='ThinkPad L390'), []),
            ('the chip is busy', {}, dict(ec={'busy': True}), []), ('an answer for Windows', {}, dict(ec={'foreign': True}), []), ('backend thinkpad', {'backend': 'thinkpad'}, {}, [])]
    ps = []
    for name, cfg, hw, args in todo:
        t = Think(mk, cfg, **hw)
        t.pc.start(*args)
        ps.append((name, t))
    for name, t in ps:
        pc = t.pc
        if name == '-Shadow':
            t.now = lambda t=t: rd(os.path.join(t.pc.dir, 'shadow', 'fan-auto.json')).get('now') or {}
        ok(pc.until(lambda: t.now().get('cpu') == 64, 12) is not None, 'thinkpad only there, %s: the CPU temp is shown' % name)
        if name == 'backend thinkpad':
            ok(t.driven() is not None, 'thinkpad only there, %s: driven' % name)
            ok(t.stop(), 'thinkpad only there, %s: stopped' % name)
            continue
        if name.startswith('another'):
            ok(t.file('ec.log') == '' and not os.path.exists(os.path.join(pc.hw, 'ec.2f')), 'thinkpad only there, %s: the chip is not even read' % name)
            ok(('not a ThinkPad' in pc.log()) == ('thinkpad' in name) and 'embedded' not in pc.log(), 'thinkpad only there, %s: no word about it but when asked for' % name)
        if name.startswith('a model'):
            ok(t.file('ec.log') == '' and "fan works another way" in pc.log() and not t.now().get('rpm'), 'thinkpad only there, %s: the chip is not even read, the log says why, no speed shown' % name)
        if name.startswith(('backend', '-')):
            ok(t.now().get('rpm') == 5373, 'thinkpad only there, %s: the speed is shown (%s)' % (name, t.now().get('rpm')))
        time.sleep(1.5)
        if name == '-Shadow':
            open(os.path.join(pc.dir, 'shadow', 'fan-curve.stop'), 'w').close()
        ok(t.stop() and not t.writes() and t.record() is None, 'thinkpad only there, %s: no register is written, no record' % name)
        ok('drained' not in t.file('ec.log'), 'thinkpad only there, %s: no answer of Windows is taken' % name)
    # the chip was only busy for a while
    t = Think(mk, ec={'busy': True})
    t.pc.start()
    t.pc.until(lambda: t.now().get('cpu') == 64, 12)
    t.pc.set(ec=THINK['ec'])
    ok(t.driven(16) is not None, 'thinkpad, chip busy at the start: found and driven soon after')
    t.pc.set(ec=dict(THINK['ec'], busy=True))
    ok(t.pc.until(lambda: "did not take the ThinkPad's fan back" in t.pc.log(), 25) is not None and t.record() == '80', 'thinkpad, chip busy for good: the log warns, the record stays')
    t.temp(66)
    t.pc.set(ec=dict(THINK['ec'], busy=True))
    ok(t.pc.until(lambda: t.now().get('cpu') == 66, 12) is not None and ' error: ' not in t.pc.log(), 'thinkpad, chip busy for good: the CPU temp is still shown')
    t.pc.set(ec=THINK['ec'])
    t.pc.until(lambda: 'fallback: ' in t.pc.log() or t.driven(0.1) is not None, 10)
    ok(t.stop() and t.reg() == '80' and t.record() is None, 'thinkpad, chip answers again: handed back')
    t.clean('thinkpad, busy')


@test
def thinkpad_left_over(mk):
    """both programs ended by force, or a hand-back that did not take: the next start, whatever the config says by then"""
    for name, then in [('the next start', 'auto'), ('the next start, another backend by then', 'none'), ('-RestoreAuto', '')]:
        t = Think(mk)
        pc = t.pc
        pc.start()
        t.driven()
        a = pc.loop()
        kill(pc.p.pid)
        kill(a)
        pc.until(lambda: not pc.left(), 5)
        ok(t.reg() != '80' and t.record() == '80', 'thinkpad, both killed: the level stays, on record (%s)' % t.reg())
        # a record of an earlier start of Windows counts too
        f = os.path.join(pc.dir, 'fan-defaults.json')
        j = rd(f)
        json.dump(dict(j, bootId=1), open(f, 'w'))
        n = len(t.writes())
        if then:
            json.dump(dict(json.load(open(pc.cfg)), backend=then), open(pc.cfg, 'w'))
            pc.start()
            pc.until(lambda: "the ThinkPad's fan is back with the firmware" in pc.log(), 10)
            ok(t.writes()[n:n + 1] == [('2f', '80', 'record=1')], 'thinkpad, both killed, %s: handed back before anything else' % name)
            ok((t.driven(6 if then == 'auto' else 3) is not None) == (then == 'auto'), 'thinkpad, both killed, %s: then %s' % (name, 'driven' if then == 'auto' else 'left alone'))
            ok(t.stop() and t.reg() == '80' and t.record() is None, 'thinkpad, both killed, %s: stopped, with the firmware' % name)
        r = pc.run('-RestoreAuto')
        ok(r.returncode == 0 and t.reg() == '80' and t.record() is None, 'thinkpad: -RestoreAuto, exit 0 (%s)' % r.stdout.strip()[-120:])
        n = len(t.writes())
        ok(pc.run('-RestoreAuto').returncode == 0 and len(t.writes()) == n, 'thinkpad: -RestoreAuto with the fan at the firmware writes nothing')
        t.clean('thinkpad, both killed, ' + name)
    # the firmware does not take it: tried again, said loudly, as fast as it goes, and the next try gets it
    t = Think(mk)
    pc = t.pc
    pc.start()
    t.driven()
    pc.set(ec=dict(THINK['ec'], refuse=[128]))
    ok(t.stop() is not None and pc.until(lambda: not pc.left(), 20) is not None, 'thinkpad, the hand-back does not take: the programs still end')
    ok(t.reg() == '07' and t.record() == '80' and 'WARNING' in pc.log() and 'exit: fan restore failed' in pc.log() and pc.run('-RestoreAuto').returncode == 1, 'thinkpad, the hand-back does not take: the log warns, highest level, still on record')
    pc.set(ec=THINK['ec'])
    ok(pc.run('-RestoreAuto').returncode == 0 and t.reg() == '80' and t.record() is None, 'thinkpad: the firmware takes it again: -RestoreAuto hands it back')


@test
def thinkpad_answer_left(mk):
    """an answer nobody fetches stands in the port (a program was ended in the middle of a read), or one of ours comes late: the firmware gets the fan all the same"""
    def left(t):
        open(os.path.join(t.pc.hw, 'ec.obf'), 'w').close()

    gone = lambda t: not os.path.exists(os.path.join(t.pc.hw, 'ec.obf'))
    a, b, c, d, e = [Think(mk) for _ in range(5)]
    for t in (a, b, c, d, e):
        t.pc.start()
    for t in (a, b, c, d, e):
        ok(t.driven(16) is not None, 'thinkpad, answer left: driven')
    # too hot with the answer there
    left(a)
    a.pc.set(cpu=dict(THINK['cpu'], temps={'CPU Package': 99}))
    a.auto(16, 'thinkpad, answer left, 99 C')
    ok(a.stop() and a.reg() == '80' and a.record() is None and gone(a), 'thinkpad, answer left, 99 C: stopped')
    # turned off with the answer there
    left(b)
    ok(b.stop() and b.reg() == '80' and b.record() is None and gone(b), 'thinkpad, answer left: turned off, with the firmware')
    # the loop ended in the middle of a read: the watcher hands back, a new loop drives
    left(c)
    n = len(c.writes())
    kill(c.pc.loop())
    ok(c.pc.until(lambda: c.writes()[n:n + 1] == [('2f', '80', 'record=1')], 8) is not None, 'thinkpad, loop ended in a read: handed back')
    ok(c.driven(25) is not None and c.stop() and c.reg() == '80', 'thinkpad, loop ended in a read: driven again, stopped')
    # both ended, then the program that hands back
    kill(d.pc.p.pid)
    kill(d.pc.loop())
    d.pc.until(lambda: not d.pc.left(), 5)
    left(d)
    r = d.pc.run('-RestoreAuto')
    ok(r.returncode == 0 and d.reg() == '80' and d.record() is None and gone(d), 'thinkpad, both ended in a read: -RestoreAuto hands back (exit %d, %s)' % (r.returncode, d.reg()))
    # the chip stalls once, its answer comes after every try is over
    e.pc.set(ec=dict(THINK['ec'], late=1200))
    time.sleep(4)
    e.pc.set(cpu=dict(THINK['cpu'], temps={'CPU Package': 99}), ec=dict(THINK['ec'], late=1200))
    e.auto(16, 'thinkpad, late answer, 99 C')
    ok(e.stop() and e.reg() == '80' and e.record() is None, 'thinkpad, late answer, 99 C: stopped')
    for t, w in ((a, 'answer left, 99 C'), (b, 'answer left, turned off'), (c, 'loop ended in a read'), (d, 'both ended in a read'), (e, 'late answer')):
        t.clean('thinkpad, ' + w)


@test
def thinkpad_answers_lost(mk):
    """the first answer after a rest is lost, as on a real one, and every 7th besides: driven on, every poll with its speed"""
    t = Think(mk, ec=dict(THINK['ec'], lost=7, rests=100, windows=128))
    t.pc.start()
    ok(t.driven(16) is not None, 'thinkpad, answers lost: driven')
    got = []
    for _ in range(40):
        got.append(t.now().get('rpm'))
        time.sleep(0.5)
    log = t.pc.log()
    ok(None not in got, 'thinkpad, answers lost: the speed is there at every look (%d of %d without)' % (got.count(None), len(got)))
    bad = [x for x in log.splitlines() if ' error: ' in x or 'fallback: ' in x or 'back with the firmware' in x or 'driven again' in x or 'set again' in x]
    ok(not bad and t.reg() not in ('80', ''), 'thinkpad, answers lost: no error, still driven (%d lost)%s' % (t.file('ec.log').count('lost'), ''.join(' ' + x[:120] for x in bad[:2])))
    t.temp(99)
    t.auto(12, 'thinkpad, answers lost, 99 C')
    ok(t.stop() and t.reg() == '80' and t.record() is None, 'thinkpad, answers lost: stopped')
    t.clean('thinkpad, answers lost')


@test
def thinkpad_answers_nothing(mk):
    """the chip takes writes and answers no read any more: the firmware still gets the fan, whoever hands it back"""
    ts = [Think(mk) for _ in range(4)]
    for t in ts:
        t.pc.start()
    for t in ts:
        ok(t.driven(16) is not None, 'thinkpad, no answers: driven')
        t.pc.set(ec=dict(THINK['ec'], mute=True))
    a, b, c, d = ts
    a.pc.set(cpu=dict(THINK['cpu'], temps={'CPU Package': 99}), ec=dict(THINK['ec'], mute=True))
    a.auto(20, 'thinkpad, no answers, 99 C')
    b.stop()
    ok(b.reg() == '80' and b.record() == '80', 'thinkpad, no answers, turned off: written, and on record still')
    kill(c.pc.loop())
    c.auto(20, 'thinkpad, no answers, the loop ended')
    lp = d.pc.loop()
    kill(d.pc.p.pid)
    kill(lp)
    d.pc.until(lambda: not d.pc.left(), 5)
    r = d.pc.run('-RestoreAuto')
    ok(r.returncode == 1 and d.reg() == '80', 'thinkpad, no answers, both ended: -RestoreAuto writes it and says that it cannot tell (exit %d, %s)' % (r.returncode, d.reg()))
    for t in (a, c):
        t.pc.set(ec=THINK['ec'])
    d.pc.set(ec=THINK['ec'])
    ok(d.pc.run('-RestoreAuto').returncode == 0 and d.record() is None, 'thinkpad, no answers, then some again: off the record')
    for t in (a, c):
        ok(t.stop() and t.reg() == '80', 'thinkpad, no answers, then some again: stopped')
    for t in ts:
        t.clean('thinkpad, no answers')


@test
def thinkpad_one_poll(mk):
    t = Think(mk)
    pc = t.pc
    r = pc.run('-Once')
    ok(r.returncode == 0 and ' level=' in r.stdout and t.reg() == '80' and t.record() is None and len(t.writes()) == 2, 'thinkpad, -Once: set for one poll, then with the firmware')
    pc.start()
    t.driven()
    n, a = len(t.writes()), t.reg()
    r = pc.run('-Once')
    ok(r.returncode == 0 and len(t.writes()) == n and t.reg() == a and t.record() == '80' and 'fan=' in r.stdout, 'thinkpad, -Once beside the fan task: only read, its record stays')
    kill(pc.loop())
    t.auto(4, 'thinkpad, -Once beside the fan task, then the loop is killed')
    t.driven()
    kill(pc.p.pid)
    t.auto(6, 'thinkpad, watcher killed')
    ok(pc.until(lambda: not pc.left(), 5) is not None, 'thinkpad, watcher killed: the loop ends with it')
    # -Calibrate walks through the levels and hands back, also when it is killed
    t = Think(mk, {'calibrateHoldSec': 5, 'intervalSec': 1})
    pc = t.pc
    pc.start('-Calibrate')
    ok(pc.until(lambda: t.reg() == '07', 10) is not None and pc.until(lambda: t.reg() == '06', 12) is not None, 'thinkpad, -Calibrate: from level 7 down')
    kill(pc.loop())
    t.auto(6, 'thinkpad, -Calibrate killed')
    t.clean('thinkpad, -Calibrate')


@test
def thinkpad_cpu_temp(mk):
    """the CPU's own sensor first; the firmware's reading of the same place when that one is gone"""
    t = Think(mk)
    pc = t.pc
    pc.start()
    ok(pc.until(lambda: t.now().get('cpu') == 64, 10) is not None, 'thinkpad, CPU temp: from the CPU itself (%s)' % t.now().get('cpu'))
    pc.set(cpu=dict(THINK['cpu'], temps={}))
    ok(pc.until(lambda: t.now().get('cpu') == 74, 6) is not None and 'cpu source: ec (was lhm)' in pc.log() and 'ceiling' not in pc.log(), 'thinkpad, CPU temp: from the firmware when the CPU does not say')
    ok(t.stop(), 'thinkpad, CPU temp: stopped')


@test
def watching_learns_nothing(mk):
    """who does not set the fan learns nothing from it: no log line, the status says why, fan-learn.json stays byte for byte"""
    prof = {'profiles': {'Balanced': {'cpuTargetC': 70, 'gpuTargetC': 78, 'learnDownPct': 20}}, 'curve': [[50, 2600], [60, 3000], [68, 3500], [74, 4000], [86, 5000]]}
    fans = ('fan', 'CPU Fan', 'System Fan #1')
    learned = json.dumps({'version': 1, 'resetAt': '', 'trims': {'Balanced': {n: -15 for n in fans}}, 'floors': {}, 'sens': {}, 'tau': {}, 'targets': {'Balanced': {n: {'cpu': 71, 'gpu': 78, 'board': 55} for n in fans}}})
    desk = {'cpu': {'name': 'C', 'temps': {'Core (Tctl/Tdie)': 79}, 'load': {'CPU Total': 50}}, 'gpu': {'name': 'G', 'temps': {'GPU Core': 50}, 'load': {'GPU Core': 5}}}
    lap = {'cpu': dict(THINK['cpu'], temps={'CPU Package': 79})}
    ps = []
    for name, think, cfg, hw, args in [('laptop, driven', True, {}, {}, []), ('laptop, backend none', True, {'backend': 'none'}, {}, []), ('laptop, -DryRun', True, {}, {}, ['-DryRun']), ('laptop, -Shadow', True, {}, {}, ['-Shadow']),
                                       ('laptop, the firmware keeps the fan', True, {}, {'ec': dict(THINK['ec'], refuse=[1, 2, 3, 4, 5, 6, 7])}, []),
                                       ('desktop, driven', False, {}, {}, []), ('desktop, backend none', False, {'backend': 'none'}, {}, []), ('desktop, -DryRun', False, {}, {}, ['-DryRun'])]:
        pc = Think(mk, dict(prof, **cfg), **dict(lap, **hw)).pc if think else mk(dict(prof, **cfg))
        if not think:
            pc.set(**desk)
        open(os.path.join(pc.dir, 'fan-learn.json'), 'w').write(learned)
        pc.start(*args)
        ps.append((name, pc))
    of = lambda name, pc: os.path.join(pc.dir, 'shadow') if 'Shadow' in name else pc.dir
    log = lambda name, pc: open(p, encoding='utf-8').read() if os.path.exists(p := os.path.join(of(name, pc), 'fan-curve.log')) else ''
    for name, pc in ps:
        if 'driven' in name:
            ok(pc.until(lambda: 'trim back to 0' in log(name, pc), 60) is not None, 'learning, %s: 79 C with a target of 70, the learned trim is gone' % name)
    time.sleep(3)
    for name, pc in ps:
        a = rd(os.path.join(of(name, pc), 'fan-auto.json')).get('learning') or {}
        for d in {pc.dir, of(name, pc)}:
            open(os.path.join(d, 'fan-curve.stop'), 'w').close()
        pc.loop()
        gone = pc.until(lambda: not pc.left(), 15) is not None
        same = [open(os.path.join(d, 'fan-learn.json')).read() == learned for d in {pc.dir, of(name, pc)}]
        said = re.findall(r'learn: (?:fan|CPU Fan|System Fan #1) \(.*', log(name, pc))
        if 'driven' in name:
            ok(gone and a.get('on') is True and same == [False] and said, 'learning, %s: on, and saved' % name)
        else:
            ok(gone and all(same) and not said, 'learning, %s: nothing learned, fan-learn.json byte for byte the same (%s)' % (name, said[:1]))
            ok(a.get('on') is False and ' while ' in a.get('why', ''), 'learning, %s: the status says why (%s)' % (name, a.get('why')))


@test
def who_never_set_a_fan_leaves_the_file(mk):
    """fan-learn.json is changed, reset or moved aside by a run that has set a fan itself, by no other, however it came to that"""
    prof = {'profiles': {'Balanced': {'cpuTargetC': 71, 'gpuTargetC': 78, 'learnUpPct': 10, 'learnDownPct': 10}}}
    fans = ('fan', 'CPU Fan', 'System Fan #1')
    # a trim over a limit the owner lowered since: cut at the start, before anybody knows who runs the fan
    over = json.dumps({'version': 1, 'resetAt': '', 'trims': {'Balanced': {n: 40 for n in fans}}, 'floors': {}, 'sens': {}, 'tau': {}, 'targets': {'Balanced': {n: {'cpu': 71, 'gpu': 78, 'board': 55} for n in fans}}})
    hot, busy = dict(THINK['cpu'], temps={'CPU Package': 99}), dict(THINK['ec'], busy=True)
    refuse = {'failSet': ['CPU Fan', 'System Fan #1', 'System Fan #2']}
    other = dict(maker='Dell Inc.')
    # (what, simulated ThinkPad?, config, hardware, switches, does it set a fan?)
    todo = [('laptop, driven', 1, {}, {}, [], True), ('laptop, chip busy at first, driven later', 1, {}, {'ec': busy}, [], True), ('laptop, too hot from the start', 1, {}, {'cpu': hot}, [], False),
            ('laptop, no temperature from the start', 1, {}, {'cpu': dict(THINK['cpu'], temps={}), 'ec': dict(THINK['ec'], regs={'78': 128})}, [], False), ('laptop, every level refused', 1, {}, {'ec': dict(THINK['ec'], refuse=[1, 2, 3, 4, 5, 6, 7])}, [], False),
            ('auto, no fan found', 1, {}, other, [], False), ('backend none', 1, {'backend': 'none'}, {}, [], False), ('-DryRun', 1, {}, {}, ['-DryRun'], False),
            ('no fan found, stop at fallback speed', 1, {'onExit': 'fallback'}, other, [], False), ('razer, no write goes through', 1, {'backend': 'razer'}, other, [], False),
            ('board, per fan, driven', 0, {}, {}, [], True), ('board, one curve, driven', 0, {'perHeader': False}, {}, [], True),
            ('board, per fan, every write refused', 0, {}, refuse, [], False), ('board, one curve, every write refused', 0, {'perHeader': False}, refuse, [], False),
            ('board, every fan switched off', 0, {'headers': [{'match': n, 'role': 'case', 'enabled': False} for n in fans[1:]]}, {}, [], False)]
    for file, text in (('a trim over the limit', over), ('a file that cannot be read', '{"trims":'), ('a reset asked for', over)):
        ps = []
        for name, think, cfg, hw, args, sets in todo:
            pc = Think(mk, dict(prof, **cfg), **hw).pc if think else mk(dict(prof, **cfg), {'FANCURVE_TEST_BATTERY': '1' if cfg.get('perHeader') is False else '0'})
            if not think:
                pc.set(**hw)
            if 'razer' in name:
                cli = os.path.join(pc.dir, 'razer-cli.cmd')
                open(cli, 'w').write('@exit /b 3')
                json.dump(dict(json.load(open(pc.cfg)), razerCli=cli), open(pc.cfg, 'w'))
            open(os.path.join(pc.dir, 'fan-learn.json'), 'w').write(text)
            if file.startswith('a reset'):
                json.dump({'version': 1, 'resetLearnAt': '2026-12-26T10:00:00'}, open(os.path.join(pc.dir, 'fan-control.json'), 'w'))
            pc.start(*args)
            ps.append((name, pc, sets))
        time.sleep(5)
        ps[1][1].set(ec=THINK['ec'])
        for name, pc, sets in ps:
            pc.until(lambda: rd(os.path.join(pc.dir, 'fan-auto.json')).get('learning') or ' error: ' in pc.log(), 20)
        ps[1][1].until(lambda: ' level=' in ps[1][1].log(), 25)
        time.sleep(3)
        for name, pc, sets in ps:
            a = rd(os.path.join(pc.dir, 'fan-auto.json')).get('learning') or {}
            pc.loop()
            open(os.path.join(pc.dir, 'fan-curve.stop'), 'w').close()
            gone = pc.until(lambda: not pc.left(), 25) is not None
            f = os.path.join(pc.dir, 'fan-learn.json')
            now, aside = open(f).read() if os.path.exists(f) else None, os.path.exists(f + '.bad')
            if sets:
                ok(gone and a.get('on') is True and now not in (None, text) and aside == ('read' in file), 'learned file, %s, %s: taken over' % (file, name))
            else:
                # where no write at all goes through every poll is an error: no status is written
                ok(gone and now == text and not aside and (a.get('on') is False and a.get('why') or not a and ' error: ' in pc.log()), 'learned file, %s, %s: as it was (%s%s)' % (file, name, a.get('why'), '' if now == text else ', now %s' % str(now)[:80]))


@test
def dry_run_drops_its_console(mk):
    """-DryRun and -Shadow started by the task scheduler: no black window; started from a shell they keep writing there"""
    u32 = ctypes.WinDLL('user32')

    def consoles():
        v = []

        def each(h, _):
            n, p = ctypes.create_unicode_buffer(64), W.DWORD()
            u32.GetClassNameW(W.HWND(h), n, 64)
            u32.GetWindowThreadProcessId(W.HWND(h), ctypes.byref(p))
            if n.value == 'ConsoleWindowClass':
                v.append(p.value)
            return True
        u32.EnumWindows(ctypes.WINFUNCTYPE(W.BOOL, W.HWND, W.LPARAM)(each), 0)
        return v
    si = lambda: subprocess.STARTUPINFO(dwFlags=subprocess.STARTF_USESHOWWINDOW, wShowWindow=0)
    for a in ('-DryRun', '-Shadow'):
        d = 'shadow' if a == '-Shadow' else '.'
        for shell in (False, True):
            pc = mk()
            f = os.path.join(pc.dir, 'out.txt')
            cmd = 'cmd.exe /c ""%s" -Config "%s" %s & echo ended %%errorlevel%%"' % (pc.exe, pc.cfg, a) if shell else [pc.exe, '-Config', pc.cfg, a]
            pc.p = subprocess.Popen(cmd, env=pc.env, startupinfo=si(), creationflags=subprocess.CREATE_NEW_CONSOLE)
            own(pc.p.pid)
            pc.pids.add(pc.p.pid)
            log = lambda: open(os.path.join(pc.dir, d, 'fan-curve.log'), encoding='utf-8').read() if os.path.exists(os.path.join(pc.dir, d, 'fan-curve.log')) else ''
            ok(pc.until(lambda: 'would set CPU Fan' in log(), 12) is not None, 'console, %s%s: it runs' % (a, ' from a shell' if shell else ''))
            pc.loop()
            time.sleep(1)
            there = pc.p.pid in consoles()
            ok(there == shell and running(pc.p.pid), 'console, %s%s' % (a, ' from a shell: its window stays' if shell else ' by the scheduler: no window is left, it runs on'))
            open(os.path.join(pc.dir, d, 'fan-curve.stop'), 'w').close()
            ok(pc.until(lambda: not pc.left(), 8) is not None, 'console, %s: stopped, nothing left' % a)
    pc = mk()
    r = pc.run('-DryRun', '-Once')
    ok('would set CPU Fan' in r.stdout, 'console, -DryRun with its output taken: it is all there')


class Blade:
    """a simulated Razer laptop: its fan device is the file razer.state, razer.log has every question and every write (hw.rs)"""

    def __init__(self, mk, cfg=None, env=None, cli=False, **hw):
        # no razer-cli of the PC the tests run on
        root = os.environ['SystemRoot'] + '\\System32'
        self.pc = mk(dict({'backend': 'auto', 'perHeader': False, 'verifyEveryLoops': 2}, **(cfg or {})), dict({'FANCURVE_TEST_BATTERY': '1', 'FANCURVE_TEST_HANGMS': '6000', 'PATH': '%s;%s\\WindowsPowerShell\\v1.0' % (root, root)}, **(env or {})))
        self.cli = os.path.join(self.pc.dir, 'razer-cli.ps1')
        if cli:
            open(self.cli, 'w').write(RAZER)
            json.dump(dict(json.load(open(self.pc.cfg)), razerCli=self.cli), open(self.pc.cfg, 'w'))
        self.pc.set(**dict(dict(maker='Razer', sku='RZ09-0423NEG3', razer={}, headers=[]), **hw))

    def file(self, n, d=None):
        for _ in range(100):
            try:
                return open(os.path.join(d or self.pc.hw, n), encoding='utf-8').read()
            except FileNotFoundError:
                return ''
            except OSError:
                time.sleep(0.01)
        return ''

    def put(self, n, t):
        f = os.path.join(self.pc.hw, n)
        for _ in range(100):
            try:
                open(f, 'w').write(t)
                return
            except OSError:
                time.sleep(0.01)

    state = lambda s: s.file('razer.state').split()
    manual = lambda s: s.state()[1::3] == ['manual', 'manual']
    rpm = lambda s: int(s.state()[2]) * 100 if s.manual() and s.state()[2] == s.state()[5] else 0
    writes = lambda s: [l.split(' write ')[1] for l in s.file('razer.log').splitlines() if ' write ' in l]
    calls = lambda s: s.file('calls.txt', s.pc.dir)
    record = lambda s: rd(os.path.join(s.pc.dir, 'fan-defaults.json'))
    auto = lambda s: rd(os.path.join(s.pc.dir, 'fan-auto.json'))
    now = lambda s: s.auto().get('now') or {}
    hot = lambda s, t: s.pc.set(cpu={'name': 'Fake CPU', 'temps': {'Core (Tctl/Tdie)': t}})
    driven = lambda s, sec=15: s.pc.until(lambda: len(s.state()) == 6 and s.rpm() > 0, sec)

    def stop(self, sec=20):
        self.pc.loop()
        open(os.path.join(self.pc.dir, 'fan-curve.stop'), 'w').close()
        return self.pc.until(lambda: not self.pc.left(), sec) is not None

    def restarted(self):
        """how often the watcher had to start the loop again"""
        return self.pc.log().count('watcher: started again')


@test
def razer_direct(mk):
    """the owner's own config (razerCli and pid): the app sets the fan itself, razer-cli is never started"""
    t = Blade(mk, {'pid': '0x028b', 'backend': 'razer'}, cli=True, razer={'pid': '028b', 'power': [4, 4], 'real': [2700, 2900]})
    pc = t.pc
    pc.start()
    ok(t.driven() is not None and 'fan backend: razer (direct, Razer Blade 17 (2022), USB id 028b)' in pc.log(), 'razer direct: driven, the log says how')
    ok(t.writes()[:4] == ['0d02 01 01 04 01 record=1', '0d02 01 02 04 01 record=1', '0d01 00 01 1e record=1', '0d01 00 02 1e record=1'], 'razer direct: on record first, the power mode as it was, then both speeds (%s)' % t.writes()[:4])
    ok(t.record().get('razer') == t.cli, 'razer direct: 2.1.3 would find its razer-cli in the record')
    ok(pc.until(lambda: t.now().get('rpm') == 2900 and t.now().get('measured') is True, 8) is not None, 'razer direct: fan-auto.json has the speed the fan has, not the one set (%s)' % t.now())
    f = (t.auto().get('fans') or [{}])[0]
    ok(f.get('rpm') == 2900 and f.get('setRpm') == 3000 and f.get('mode') == 'razer', 'razer direct: and the fan\'s row both (%s)' % f)
    t.hot(74)
    ok(pc.until(lambda: t.rpm() == 4000, 12) is not None and ' -> ' in pc.log() and ' rpm fan=2900 ' in pc.log(), 'razer direct: follows the curve, the real speed in the log')
    kill(pc.loop())
    ok(pc.until(lambda: any(w.startswith('0d02 01 02 04 00') for w in t.writes()), 8) is not None and pc.until(lambda: t.rpm() == 4000, 15) is not None, 'razer direct, loop ended: handed back by the watcher, then driven on')
    ok(t.stop() and t.state()[:2] == ['4', 'auto'] and t.state()[4] == 'auto' and not t.record() and 'exit: fan back to auto (razer)' in pc.log(), 'razer direct: stopped, the fan with the laptop, no record')
    ok(t.calls() == '', 'razer direct: razer-cli was never started')
    ok(set(w[:4] for w in t.writes()) == {'0d01', '0d02'} and pc.ctl() == ['?'] * 4, 'razer direct: no other command is ever written')


@test
def razer_direct_state_unread(mk):
    """the mode does not read: a hotter CPU gets its faster fan all the same, at once (the direct twin of razer_state_unread)"""
    ts = []
    for name, spec in (('no answer', {'status': {'0d82': 4}}), ('refused', {'status': {'0d82': 3}}), ('busy', {'busy': True}), ('answers of others', {'wrongId': True})):
        for temp, want in ((79, 4000), (95, 5000)):
            t = Blade(mk, {'pid': '0x028b', 'verifyEveryLoops': 1})
            t.name, t.spec, t.temp, t.want = '%s, %d C' % (name, temp), spec, temp, want
            t.pc.start()
            ts.append(t)
    for t in ts:
        # the first write must be over, as the report says: one that is cut off rightly leaves the fan in automatic
        ok(t.pc.until(lambda: t.rpm() == 3000 and (t.auto().get('fans') or [{}])[0].get('setRpm') == 3000, 15) is not None, 'razer unread, %s: driven at first' % t.name)
        t.pc.set(razer=t.spec)
        t.hot(t.temp)
    for t in ts:
        ok(t.pc.until(lambda: t.rpm() >= t.want, 30) is not None, 'razer unread, %s: the faster speed goes out (%s)' % (t.name, t.state()))
    for t in ts:
        t.pc.set(razer={})
        ok(t.stop(30) and t.state()[1::3] == ['auto', 'auto'] and not t.record(), 'razer unread, %s: stopped, the fan with the laptop' % t.name)


@test
def razer_direct_no_speed(mk):
    """a laptop that takes manual but no speed: never left in manual at an old speed while it is hot"""
    ts = []
    for code in (3, 4):
        for late in (False, True):
            t = Blade(mk, {'pid': '0x028b', 'verifyEveryLoops': 1}, razer={} if late else {'status': {'0d01': code}})
            t.name, t.late, t.code = 'status %d %s' % (code, 'later' if late else 'from the start'), late, code
            if not late:
                t.put('razer.state', '0 auto 26 0 auto 26')
                t.hot(95)
            t.pc.start()
            ts.append(t)
    for t in [t for t in ts if t.late]:
        ok(t.driven() is not None, 'razer no speed, %s: driven at first' % t.name)
        t.pc.set(razer={'status': {'0d01': t.code}})
        t.hot(95)
    for t in ts:
        ok(t.pc.until(lambda: 'its own automatic has the fan' in t.pc.log(), 40) is not None and t.state()[1::3] == ['auto', 'auto'], 'razer no speed, %s: the laptop has its fan back (%s)' % (t.name, t.state()))
    seen = [set() for _ in ts]
    end = time.time() + 12
    while time.time() < end:
        for t, s in zip(ts, seen):
            s.add(tuple(t.state()[1::3]))
        time.sleep(0.05)
    for t, s in zip(ts, seen):
        ok(s == {('auto', 'auto')}, 'razer no speed, %s: and keeps it (%s)' % (t.name, s))
        ok('its own automatic has the fan' in (t.now().get('why') or ''), 'razer no speed, %s: the window says so (%s)' % (t.name, t.now().get('why')))
        ok(t.restarted() == 0, 'razer no speed, %s: the loop runs on' % t.name)
        log = t.pc.log().split('its own automatic has the fan', 1)[1]
        ok(' rpm fan=' not in log and 'keeps taking' not in log and not re.search(r'fallback \d+ rpm', log), 'razer no speed, %s: the log does not say that a speed was set (%s)' % (t.name, log[-300:]))
        t.pc.set(razer={})
    for t in ts:
        ok(t.pc.until(lambda: t.rpm() == 5000, 45) is not None, 'razer no speed, %s: takes speeds again: driven again (%s)' % (t.name, t.state()))
        ok(t.stop() and t.state()[1::3] == ['auto', 'auto'] and not t.record(), 'razer no speed, %s: stopped, handed back' % t.name)


@test
def razer_direct_bad_answers(mk):
    """busy, answers for others, garbled, slow: it costs time, not the fan"""
    ts = [(n, Blade(mk, razer=dict(r, real=[2500, 2500]))) for n, r in [('busy', {'busy': 2}), ('another id', {'wrongId': 3}), ('another command', {'wrongCmd': 4}), ('a bad sum', {'badCrc': 3}), ('slow', {'slow': 40}), ('the real speed is not known', {'status': {'0d88': 5}})]]
    for _, t in ts:
        t.pc.start()
    for n, t in ts:
        last = n.startswith('the real')
        if last:
            # not at the start: a device that does not answer every question is not driven by itself
            ok(t.pc.until(lambda: 'monitor-only' in t.pc.log(), 12) is not None and not t.writes(), 'razer direct, %s: not driven, nothing written' % n)
            t.pc.set(razer={'real': [2500, 2500]})
            ok(t.driven(25) is not None and t.pc.until(lambda: t.now().get('rpm') == 2500, 6) is not None, 'razer direct: it answers now: found and driven soon after')
            t.pc.set(razer={'status': {'0d88': 5}})
            ok(t.pc.until(lambda: 'rpm' in t.now() and t.now()['rpm'] is None, 6) is not None, 'razer direct, %s: none is shown, never the one set (%s)' % (n, t.now()))
        ok(t.driven() is not None, 'razer direct, %s: driven' % n)
        t.hot(79)
        ok(t.pc.until(lambda: t.rpm() >= 4500, 20) is not None, 'razer direct, %s: follows the temp (%d)' % (n, t.rpm()))
    time.sleep(4)
    for n, t in ts:
        ok(' error: ' not in t.pc.log() and t.restarted() == 0, 'razer direct, %s: no error, no restart' % n)
        ok(t.stop() and not t.manual() and not t.record(), 'razer direct, %s: stopped, handed back' % n)


@test
def razer_direct_hangs(mk):
    """the driver does not come back: the loop goes on, asks once at a time, and has the fan again when it answers"""
    t = Blade(mk)
    pc = t.pc
    pc.start()
    t.driven()
    lp = pc.loop()
    was = t.rpm()
    pc.set(razer={'hang': True})
    pc.until(lambda: 'hangs' in t.file('razer.log'), 8)
    t.hot(61)
    ok(pc.until(lambda: t.now().get('cpu') == 61 and t.now().get('rpm') is None, 8) is not None, 'razer hangs: the temps go on, no speed is made up (%s)' % t.now())
    t.hot(95)
    time.sleep(9)
    ok(pc.loop() == lp and t.restarted() == 0, 'razer hangs for 10 s at 95 C: the loop was never held up, no restart by the watcher')
    ok(t.file('razer.log').count(' hangs') == 1, 'razer hangs: one call, no second one beside it')
    ok('next try in 5 s' in pc.log() and 'a faster fan does not wait: tried again at the next poll' in pc.log(), 'razer hangs: a pause for the others, none for a faster fan')
    pc.set(razer={})
    s = pc.until(lambda: t.rpm() == 5000, 10)
    ok(was < 5000 and s is not None and s < 5, 'razer answers again: 5000 rpm at the next poll (%.1f s)' % (s or 99))
    # gone and back, twice: a sleep, a driver that starts again
    for _ in range(2):
        pc.set(razer={'absent': True})
        time.sleep(4)
        t.put('razer.state', '0 auto 32 0 auto 32')
        pc.set(razer={})
        ok(pc.until(lambda: t.rpm() == 5000, 14) is not None, 'razer gone for 4 s: found again by itself')
    # Turn off while it hangs: ended in time, still on record; the next hand-back gets through
    pc.set(razer={'hang': True})
    time.sleep(1.5)
    t0 = time.time()
    ok(t.stop(25) and t.record(), 'razer hangs, stopped: ended after %.0f s, still on record' % (time.time() - t0))
    r = pc.run('-RestoreAuto').returncode
    ok(r == 1 and t.record(), 'razer hangs, -RestoreAuto: says that it failed (%d)' % r)
    pc.set(razer={})
    ok(pc.run('-RestoreAuto').returncode == 0 and not t.manual() and not t.record(), 'razer answers again, -RestoreAuto: handed back, no record')


@test
def razer_direct_taken_back(mk):
    """another program (Synapse) puts the fan back to auto, or changes the power mode with it"""
    t = Blade(mk, {'verifyEveryLoops': 1})
    pc = t.pc
    pc.start()
    t.driven()
    n = 0
    for i in range(8):
        t.put('razer.state', '%d auto 26 %d auto 26' % (i % 3, i % 3))
        n += pc.until(lambda: t.rpm() == 3000, 6) is not None and t.state()[0] == str(i % 3)
        time.sleep(0.6)
    said = pc.log().count('(re-assert)')
    ok(n == 8, 'razer taken back 8 times: taken again each time, in the power mode it has then (%d)' % n)
    ok(said == 3 and pc.log().count('keeps taking the fan back') == 1, 'razer taken back 8 times: 3 lines and one that says so (%d)' % said)
    ok(t.stop() and not t.manual(), 'razer taken back: stopped')
    # so fast that a speed never stays
    t = Blade(mk, {'verifyEveryLoops': 5}, razer={'takesBack': True})
    pc = t.pc
    pc.start()
    pc.until(lambda: len(t.writes()) > 40, 20)
    a, l = t.auto(), len(pc.log().splitlines())
    ok(len(t.writes()) > 40 and pc.log().count('did not take its speed') == 1 and pc.log().count('(re-assert)') <= 3, 'razer taken back at once: tried at every poll, said once')
    time.sleep(4)
    ok(len(pc.log().splitlines()) - l <= 1 and t.now().get('rpm') == 3200, 'razer taken back at once: a quiet log, the real speed is shown (%s)' % t.now())
    ok((a.get('learning') or {}).get('on') is False, 'razer taken back at once: nothing is learned from it')
    ok(t.stop() and not t.record(), 'razer taken back at once: stopped, no record left')


@test
def razer_direct_refuses_auto(mk):
    # the device far too slow, razer-cli runs and says no: then it sets the full speed
    t = Blade(mk, cli=True, razer={'slow': 1200})
    t.put('razer.state', '0 manual 26 0 manual 26')
    json.dump({'razer': t.cli, 'headers': {}}, open(os.path.join(t.pc.dir, 'fan-defaults.json'), 'w'))
    open(t.cli, 'w').write(RAZER.replace("if ($l -match 'fan auto') {", "if ($l -match 'fan auto') { exit 3;"))
    ok(t.pc.run('-RestoreAuto').returncode == 1 and t.calls().split('\n') == ['auto fan auto', 'auto fan manual', 'auto fan rpm 5000', ''] and t.record(), 'razer, the device too slow and razer-cli says no to auto: 5000 rpm by razer-cli, on record (%s)' % t.calls().split('\n'))
    # nobody drove it here, and it does not go back: the record of the full speed names razer-cli for an older version
    t = Blade(mk, {'pid': '0x028b'}, cli=True, razer={'refuseAuto': True})
    t.put('razer.state', '0 manual 26 0 manual 26')
    ok(t.pc.run('-RestoreAuto').returncode == 1 and t.rpm() == 5000 and t.record().get('razer') == t.cli, 'razer refuses auto, -RestoreAuto: full speed, razer-cli on record (%s)' % t.record().get('razer'))
    for how in (True, 'quietly'):
        t = Blade(mk, razer={'refuseAuto': how})
        t.pc.start()
        t.driven()
        ok(t.stop(40) and t.rpm() == 5000 and t.record() and 'run at 5000 rpm instead' in t.pc.log(), 'razer refuses auto (%s): at full speed, still on record, the log says so (%d)' % (how, t.rpm()))
        t.pc.set(razer={})
        ok(t.pc.run('-RestoreAuto').returncode == 0 and not t.manual() and not t.record(), 'razer refuses auto (%s): later handed back by -RestoreAuto' % how)


@test
def razer_which_laptops(mk):
    """driven by itself: a Razer laptop on the list that answers. Everything else is only looked at, or not even that"""
    mouse = {'pid': '009c', 'outside': True}
    todo = [('another laptop', {}, dict(razer={'pid': '0270', 'real': [2400, 2300]}), 'watch'), ('another laptop, asked for', {'backend': 'razer'}, dict(razer={'pid': '0270'}), 'drive'), ('another laptop, its pid in the config', {'pid': '0x0270'}, dict(razer={'pid': '0270', 'real': [2400, 2300]}), 'watch'),
            ('a mouse on a Razer laptop', {}, dict(razer=mouse), 'none'), ('a mouse on a Razer laptop, backend razer', {'backend': 'razer', 'pid': '0x009c'}, dict(razer=mouse), 'none'), ('a mouse on another PC, backend razer', {'backend': 'razer'}, dict(maker='Gigabyte', sku='', razer=mouse), 'off'),
            ('another maker', {}, dict(maker='LENOVO'), 'off'), ('a Razer PC that is no laptop', {'backend': 'razer', 'pid': '0x028b'}, dict(sku='RZ03-0339'), 'off'), ('backend none', {'backend': 'none'}, dict(razer={'real': [2400, 2300]}), 'show'), ('razerVia cli, no razer-cli', {'razerVia': 'cli', 'backend': 'razer'}, {}, 'off'),
            ('-DryRun', {}, dict(razer={'real': [2400, 2300]}), 'show'), ('a word nobody knows in razerVia', {'razerVia': 'usb'}, {}, 'drive')]
    ts = [(n, how, Blade(mk, c, **hw)) for n, c, hw, how in todo]
    for n, _, t in ts:
        t.pc.start(*(['-DryRun'] if n == '-DryRun' else []))
    for n, how, t in ts:
        pc = t.pc
        ok(pc.until(lambda: t.now().get('cpu') == 60.5 or ' error: ' in pc.log(), 15) is not None, 'razer, %s: the loop runs' % n)
        if how == 'drive':
            ok(t.driven() is not None, 'razer, %s: driven' % n)
        else:
            time.sleep(1.5)
            ok(not t.writes() and not t.record(), 'razer, %s: nothing is written' % n)
        if how in ('watch', 'show'):
            ok(t.now().get('rpm') == 2400, 'razer, %s: the speed is shown (%s)' % (n, t.now()))
        if how in ('off', 'none'):
            ok(t.file('razer.log') == '' and not t.now().get('rpm'), 'razer, %s: not even asked' % n)
        if how == 'watch':
            ok(pc.log().count('turn on "Let this app drive the fans" in the window') == 1 and 'fan-curve.json and' not in pc.log(), 'razer, %s: one line says what to do' % n)
        if n.startswith('a word'):
            ok("razerVia 'usb' unknown (auto, direct or cli), using auto" in pc.log(), 'razer, %s: the log says so' % n)
        ok(t.stop() and (how == 'drive' or not t.writes()) and not t.record(), 'razer, %s: stopped' % n)
    t = ts[0][2]
    ok(t.pc.run('-RestoreAuto').returncode == 0 and not t.writes(), 'razer, another laptop, Turn off: nothing to hand back, nothing written')


@test
def razer_only_the_list(mk):
    """a model off the list is driven by nobody, by razer-cli neither, busy or not; and none that leaves a question open"""
    pid = {'pid': '0x0270'}
    todo = [('one read not known', pid, {'pid': '0270', 'status': {'0d88': 5}}), ('busy', pid, {'pid': '0270', 'busy': True}), ('busy, no pid in the config', {}, {'pid': '0270', 'busy': True}), ('not there', pid, {'absent': True}),
            ('razerVia cli', dict(pid, razerVia='cli'), {'pid': '0270'}), ('razerVia cli, no pid in the config', {'razerVia': 'cli'}, {'pid': '0270'})]
    ts = [(n, Blade(mk, c, cli=True, razer=r)) for n, c, r in todo]
    for _, t in ts:
        t.pc.start()
    time.sleep(6)
    for n, t in ts:
        ok(' fan ' not in t.calls() and not t.writes() and not t.record() and 'fan backend: none (this Razer laptop (USB id 0270) is new' in t.pc.log(), 'razer off the list, razer-cli there, %s: not driven, the log says why' % n)
        ok('razerVia' not in n or t.file('razer.log') == '', 'razer off the list, %s: not asked either' % n)
        ok(t.stop() and t.pc.run('-RestoreAuto').returncode == 0 and ' fan ' not in t.calls() and not t.writes(), 'razer off the list, %s: turned off, nothing written' % n)
    # on the list, but it says no to the real speed: with a pid, left on record by an earlier run, or only later in the run.
    # Only the backend by name drives such a laptop (razer_set_not_read)
    no = {'status': {'0d88': 5}}
    ts = [(n, Blade(mk, c, razer=r)) for n, c, r in [('its pid in the config', {'pid': '0x028b'}, no), ('on record', {'pid': '0x028b'}, no), ('away at the start', {'pid': '0x028b'}, {'absent': True})]]
    for n, t in ts:
        if n == 'on record':
            t.put('razer.state', '4 manual 26 4 manual 26')
            json.dump({'razer': None, 'razerDirect': True, 'headers': {}}, open(os.path.join(t.pc.dir, 'fan-defaults.json'), 'w'))
        t.pc.start()
    time.sleep(3)
    ts[2][1].pc.set(razer=no)
    time.sleep(12)
    for n, t in ts:
        ok(not [w for w in t.writes() if w.startswith('0d01')] and not t.manual() and not t.record() and 'does not answer every question' in t.pc.log(), 'razer, one read is refused, %s: not driven, with the laptop (%s)' % (n, t.writes()))
        t.pc.set(razer={})
        ok(t.driven(20) is not None and t.stop() and not t.manual(), 'razer, %s: it answers them all now: driven' % n)


NO_REAL = {'pid': '0233', 'status': {'0d88': 5}}


@test
def razer_set_not_read(mk):
    """a laptop nobody tried that does not know the question for its real speed: driven when the config names the backend, and the
    speed is never called a reading"""
    by = {'backend': 'razer'}
    t = Blade(mk, by, razer=dict(NO_REAL, power=[4, 4]))
    pc = t.pc
    pc.start()
    ok(t.driven() is not None and 'fan backend: razer (direct, USB id 0233, does not tell its real speed)' in pc.log(), 'razer set, not read: driven, the log says how')
    ok(pc.until(lambda: t.now().get('measured') is False and t.now().get('rpm') == 3000, 8) is not None, 'razer set, not read: the speed set, and that nobody read it (%s)' % t.now())
    t.hot(74)
    ok(pc.until(lambda: t.rpm() == 4000, 12) is not None and pc.until(lambda: t.now().get('rpm') == 4000, 5) is not None, 'razer set, not read: follows the curve')
    ok(' fan=' not in pc.log(), 'razer set, not read: no speed is called real in the log')
    t.hot(95)
    ok(pc.until(lambda: t.rpm() == 5000, 10) is not None, 'razer set, not read: full speed at the hard ceiling')
    kill(pc.loop())
    ok(pc.until(lambda: any(w.startswith('0d02 01 02 04 00') for w in t.writes()), 8) is not None and pc.until(lambda: t.rpm() == 5000, 15) is not None, 'razer set, not read, loop ended: handed back by the watcher, then driven on')
    pc.set(cpu={'name': 'Fake CPU', 'temps': {'Core (Tctl/Tdie)': None}}, gpu={'name': 'Fake GPU', 'temps': {}})
    time.sleep(3)
    ok(t.rpm() == 5000, 'razer set, not read, no temperature: full speed')
    ok(t.stop() and t.state()[:2] == ['4', 'auto'] and t.state()[4] == 'auto' and not t.record(), 'razer set, not read: stopped, the fan with the laptop, no record')
    ok(set(w[:4] for w in t.writes()) == {'0d01', '0d02'}, 'razer set, not read: no other command is written')
    # every program ended at once: the next hand-back finds it on record
    t = Blade(mk, by, razer=NO_REAL)
    t.pc.start()
    t.driven()
    w = t.pc.loop()
    kill(t.pc.p.pid)
    kill(w)
    ok(t.pc.until(lambda: not t.pc.left(), 10) is not None and t.record() and t.pc.run('-RestoreAuto').returncode == 0 and not t.manual() and not t.record(), 'razer set, not read, all ended by force: -RestoreAuto hands it back')
    # it says yes to every speed and keeps its own: a failed write, not a driven fan
    t = Blade(mk, by, razer=dict(NO_REAL, keeps=2000))
    t.pc.start()
    ok(t.pc.until(lambda: 'its own automatic has the fan' in t.pc.log(), 40) is not None and not t.manual() and 'the laptop has the speed 2000 / 2000 rpm after' in t.pc.log(), 'razer set, not read, it keeps its speed: counted as failed, the laptop has its fan (%s)' % t.pc.log()[-300:])
    ok(t.auto().get('learning', {}).get('on') is not True or not t.now().get('measured'), 'razer set, not read, it keeps its speed: never called read')
    t.pc.set(razer=NO_REAL)
    ok(t.pc.until(lambda: t.rpm() > 0, 45) is not None and t.stop() and not t.manual(), 'razer set, not read: it takes speeds now: driven')
    # without the word in the config nothing is set; the text names the switch. No answer, a late one and a broken one are no "I do not know"
    todo = [('not asked for', {}, NO_REAL, False), ('the mode not known', by, {'pid': '0233', 'status': {'0d82': 5, '0d88': 5}}, False), ('the set speed not known', by, {'pid': '0233', 'status': {'0d81': 5, '0d88': 5}}, False),
            ('no to one fan only', by, {'pid': '0233', 'status': {'0d88 02': 5}}, False), ('refused, not unknown', by, {'pid': '0233', 'status': {'0d88': 3}}, False)]
    ts = [(n, Blade(mk, c, razer=r)) for n, c, r, _ in todo]
    for _, t in ts:
        t.pc.start()
    time.sleep(8)
    for n, t in ts:
        ok(not t.writes() and not t.record() and t.now().get('cpu') == 60.5, 'razer, %s: nothing is written, the loop runs (%s)' % (n, t.writes()[:2]))
        ok(t.pc.log().count('turn on "Let this app drive the fans"') == (1 if n == 'not asked for' else 0), 'razer, %s: the switch is offered only where it can help' % n)
        ok(('this app cannot drive its fans' in t.pc.log()) == (n != 'not asked for'), 'razer, %s: the log says that it cannot, and only then' % n)
        ok(t.stop() and not t.writes(), 'razer, %s: stopped' % n)


@test
def razer_who_has_the_fan(mk):
    """the fan does not take the speed of this app, in every way there is: its report and its log name who has the fan, and no speed
    is called set. Then it takes speeds again, and that is said too"""
    by = {'backend': 'razer', 'verifyEveryLoops': 1}
    real = {'pid': '028b'}
    todo = [('taken back', NO_REAL, dict(NO_REAL, takesBack=True), False), ('it keeps its own speed', NO_REAL, dict(NO_REAL, keeps=2000), False),
            ('the write refused while it runs', NO_REAL, dict(NO_REAL, status={'0d88': 5, '0d01': 3}), True), ('the read-back refused while it runs', NO_REAL, dict(NO_REAL, status={'0d88': 5, '0d81': 3}), True),
            ('a known model, taken back', real, dict(real, takesBack=True), False), ('a known model, the write refused', real, dict(real, status={'0d01': 3}), True)]
    ts = []
    for name, good, bad_, late in todo:
        t = Blade(mk, by, razer=good if late else bad_)
        t.name, t.good, t.bad, t.late, t.read = name, good, bad_, late, good is real
        t.pc.start()
        ts.append(t)
    for t in ts:
        if t.late:
            ok(t.driven() is not None and t.pc.until(lambda: t.now().get('rpm') == 3000, 8) is not None, 'who has the fan, %s: driven at first' % t.name)
            t.pc.set(razer=t.bad)
            t.hot(95)
    row = lambda t: (t.auto().get('fans') or [{}])[0]
    for t in ts:
        ok(t.pc.until(lambda: t.now().get('has') == 'laptop', 30) is not None, 'who has the fan, %s: the report names the laptop (%s, %s)' % (t.name, t.now(), t.state()))
    # for some seconds: the speed asked for is nowhere the one it has
    bad_rows = {t.name: [] for t in ts}
    end = time.time() + 5
    while time.time() < end:
        for t in ts:
            a = t.auto()
            n, r = a.get('now') or {}, (a.get('fans') or [{}])[0]
            if a and (n.get('has') != 'laptop' or n.get('rpm') != (3200 if t.read else None) or r.get('rpm') != n.get('rpm') or r.get('setRpm') is not None or 'its own automatic has' not in (n.get('why') or '').replace("the laptop's own", 'its own')):
                bad_rows[t.name].append((n, r))
        time.sleep(0.1)
    for t in ts:
        ok(not bad_rows[t.name], 'who has the fan, %s: no speed is called set, and the reason is the true one (%s)' % (t.name, bad_rows[t.name][:1]))
        ok(t.state()[1::3] == ['auto', 'auto'], 'who has the fan, %s: and it is so (%s)' % (t.name, t.state()))
        polls = [l for l in t.pc.log().splitlines() if ' cpu=' in l or ' fan: the speed is not set' in l]
        ok(" not set, the laptop's own automatic has the fan" in polls[-1], 'who has the fan, %s: the log says it too (%s)' % (t.name, polls[-1][:160]))
        ok(len(polls) < 12, 'who has the fan, %s: once, not at every poll (%d)' % (t.name, len(polls)))
        if not t.late:
            ok(' -> ' not in '\n'.join(polls), 'who has the fan, %s: no line says that a speed was set' % t.name)
        t.pc.set(razer=t.good)
    for t in ts:
        ok(t.pc.until(lambda: t.rpm() > 0 and t.now().get('has') == '' and t.now().get('rpm') == t.rpm(), 45) is not None, 'who has the fan, %s: it takes speeds again, and the report says so (%s, %s)' % (t.name, t.now(), t.state()))
        ok(' -> ' in [l for l in t.pc.log().splitlines() if ' cpu=' in l][-1], 'who has the fan, %s: the log as well' % t.name)
        ok(t.stop() and not t.manual() and not t.record(), 'who has the fan, %s: stopped' % t.name)


@test
def razer_late_device(mk):
    """the fan device is not there when the fan task starts: once it answers, the log names the laptop, so the window has its switch"""
    a = Blade(mk, {'backend': 'razer'}, razer=dict(NO_REAL, absent=True))
    b = Blade(mk, {'backend': 'razer'}, razer=dict(NO_REAL, busy=True))
    lines = lambda t: re.findall(r'fan backend: (.*)', t.pc.log())
    for t in (a, b):
        t.pc.start()
        ok(t.pc.until(lambda: lines(t), 20) is not None and 'first read failed' in lines(t)[0], 'late fan device: the first line cannot say more (%s)' % lines(t))
    time.sleep(3)
    for t in (a, b):
        t.pc.set(razer=NO_REAL)
    for t in (a, b):
        ok(t.driven(40) is not None and t.pc.until(lambda: lines(t)[-1] == 'razer (direct, USB id 0233, does not tell its real speed)', 5) is not None and len(lines(t)) == 2, 'late fan device: driven, and named once it has answered (%s)' % lines(t))
        ok(t.stop() and not t.manual() and not t.record(), 'late fan device: stopped')


@test
def late_cpu_driver(mk):
    """the CPU temp driver is installed while the fan task runs: the reading comes by itself"""
    a, b = mk({}), mk({})
    for pc in (a, b):
        pc.set(cpuDriver=False)
        pc.start()
    cpu = lambda pc: (rd(os.path.join(pc.dir, 'fan-auto.json')).get('now') or {}).get('cpu')
    for pc in (a, b):
        ok(pc.until(lambda: 'PawnIO missing' in pc.log() and rd(os.path.join(pc.dir, 'fan-auto.json')).get('now'), 15) is not None and cpu(pc) is None, 'late cpu driver: no CPU temp without it')
    was = a.loop()
    time.sleep(2)
    a.set(cpuDriver=True)
    b.set(cpuDriver='broken')
    t = a.until(lambda: cpu(a) == 60.5, 60)
    ok(t is not None and a.loop() == was and a.log().count('watcher: started again') == 0, 'late cpu driver: read %.0f s after it was installed, by the same run' % (t or 99))
    ok(a.log().count('PawnIO is there now') == 1 and 'then restart the task' not in a.log(), 'late cpu driver: the log says so once')
    ok(b.until(lambda: 'the CPU temp is not read yet' in b.log(), 35) is not None and cpu(b) is None, 'a cpu driver that does not open: the log says why')
    b.set(cpuDriver=True)
    t = b.until(lambda: cpu(b) == 60.5, 60)
    ok(t is not None and b.log().count('not read yet') == 1, 'and it is read when it opens (%.0f s)' % (t or 99))


@test
def razer_which_way(mk):
    """razer-cli only where the own way finds nothing at the start, or by order; one way per run"""
    todo = [('no device', {}, {'absent': True}, 'cli'), ('it does not answer', {}, {'busy': True}, 'cli'), ('razerVia cli', {'razerVia': 'cli'}, {}, 'cli'), ('razerVia direct, no device', {'razerVia': 'direct'}, {'absent': True}, 'wait'), ('both there', {}, {}, 'direct')]
    ts = [(n, how, Blade(mk, dict({'backend': 'razer'}, **c), {'FANCURVE_TEST_HANGMS': '12000'}, cli=True, razer=r)) for n, c, r, how in todo]
    for _, _, t in ts:
        t.pc.start()
    for n, how, t in ts:
        if how == 'cli':
            ok(t.pc.until(lambda: 'auto fan rpm' in t.calls(), 40) is not None and not t.writes(), 'razer way, %s: razer-cli drives' % n)
            ok(t.pc.until(lambda: t.now().get('measured') is False, 15) is not None, 'razer way, %s: its speed is not called a reading (%s)' % (n, t.now()))
            ok(n != 'razerVia cli' or t.file('razer.log') == '', 'razer way, %s: the device is not touched' % n)
            # the device is there now: this run stays with its way
            t.pc.set(razer={})
        elif how == 'wait':
            time.sleep(2)
            ok(t.calls() == '' and ' error: ' in t.pc.log(), 'razer way, %s: razer-cli is not started' % n)
            t.pc.set(razer={})
            ok(t.driven(20) is not None and t.calls() == '', 'razer way, %s: found when it comes, and driven' % n)
        else:
            ok(t.driven() is not None and t.calls() == '', 'razer way, %s: the own way' % n)
    time.sleep(5)
    for n, how, t in ts:
        ok(how != 'cli' or not t.writes(), 'razer way, %s: no change in the middle of a run' % n)
        ok(t.stop(40) and not t.record() and (t.calls().rstrip().endswith('auto fan auto') and not t.writes() if how == 'cli' else not t.manual() and t.calls() == ''), 'razer way, %s: handed back the same way' % n)


@test
def razer_never_both(mk):
    """while a call of our own is still in the driver no razer-cli is started, whoever wants it; the way is chosen when it is back"""
    rec = {'razer': 'C:\\no-such-dir\\razer-cli.exe', 'headers': {}}
    hang, away, fine = {'hang': True}, {'absent': True}, {}
    # (what, config, on record?, after the hang, who drives then)
    todo = [('backend razer', {'backend': 'razer'}, 0, fine, 'direct'), ('its pid', {'pid': '0x028b'}, 0, fine, 'direct'), ('nothing in the config', {}, 0, fine, 'direct'), ('on record', {}, 1, fine, 'direct'),
            ('backend razer, then no device', {'backend': 'razer'}, 0, away, 'cli'), ('nothing in the config, then no device', {}, 0, away, 'cli'), ('on record, then no device', {}, 1, away, 'cli'),
            ('then one read is refused', {'pid': '0x028b', 'razerVia': 'direct'}, 0, {'status': {'0d88': 5}}, 'none'), ('then a model off the list', {}, 0, {'pid': '0270'}, 'none')]
    ts = []
    for n, c, r, after, who in todo:
        t = Blade(mk, c, cli=True, razer=dict(after if 'pid' in after else {}, **hang))
        if r:
            t.put('razer.state', '0 manual 26 0 manual 26')
            json.dump(rec, open(os.path.join(t.pc.dir, 'fan-defaults.json'), 'w'))
        t.pc.start()
        ts.append((n, after, who, t))
    time.sleep(9)
    for n, after, who, t in ts:
        ok(' hangs' in t.file('razer.log') and t.calls() == '' and t.restarted() == 0 and t.pc.loop() is not None, 'razer hangs at the start, %s: razer-cli is not started beside it, the loop runs (%s)' % (n, t.calls()[:60]))
    for _, after, _, t in ts:
        t.pc.set(razer=after)
    for n, after, who, t in ts:
        if who == 'direct':
            good = t.driven(30) is not None and t.calls() == ''
        elif who == 'cli':
            good = t.pc.until(lambda: 'fan rpm' in t.calls(), 45) is not None and not t.writes()
        else:
            time.sleep(3)
            good = not t.writes() and ' fan ' not in t.calls()
        ok(good, 'razer hangs at the start, %s, the call has come back: %s' % (n, {'direct': 'the own way drives', 'cli': 'razer-cli drives', 'none': 'nobody drives'}[who]))
    for n, _, who, t in ts:
        ok(t.stop(40) and not t.manual() and not t.record() if who != 'cli' else t.stop(40) and not t.record() and t.calls().rstrip().endswith('fan auto'), 'razer hangs at the start, %s: stopped, handed back' % n)
    # it hangs while the fan is driven: the loop, the watcher after a dead loop, the stop and -RestoreAuto keep to it too
    t = Blade(mk, {'backend': 'razer'}, cli=True)
    t.pc.start()
    t.driven()
    t.pc.set(razer=hang)
    t.hot(95)
    time.sleep(3)
    kill(t.pc.loop())
    time.sleep(8)
    ok(t.calls() == '', 'razer hangs while driven at 95 C, the loop ended by force: no razer-cli beside it')
    ok(t.stop(40) and t.pc.run('-RestoreAuto').returncode == 1 and t.calls() == '' and t.record(), 'razer hangs, stopped and -RestoreAuto: no razer-cli beside it, still on record')
    t.pc.set(razer={})
    ok(t.pc.run('-RestoreAuto').returncode == 0 and not t.manual() and not t.record() and t.calls() == '', 'razer hangs no more, -RestoreAuto: handed back')
    # a driver that is only slow: each call comes back after it was given up, then razer-cli has the device alone
    t = Blade(mk, {'backend': 'razer'}, cli=True, razer={'slow': 1200})
    t.pc.start()
    ok(t.pc.until(lambda: 'fan rpm' in t.calls(), 40) is not None and not t.writes() and t.restarted() == 0, 'razer, every call far too slow: razer-cli drives')
    n = t.file('razer.log').count(' ask ')
    time.sleep(3)
    ok(t.file('razer.log').count(' ask ') == n and t.stop(40), 'razer, every call far too slow: nothing of ours is asked beside razer-cli')
    # both useless for good: a quiet log
    t = Blade(mk, cli=True, razer={'busy': True})
    open(t.cli, 'w').write('exit 3')
    t.pc.start()
    time.sleep(32)
    l = [x for x in t.pc.log().splitlines() if ' fan: ' in x]
    ok(len(l) <= 4 and t.stop(40), 'razer, neither way answers: said once (%d lines)' % len(l))


@test
def razer_slow_hand_back(mk):
    """a device whose calls all come back, only far too late: every hand-back goes on to razer-cli, after the last call has ended"""
    rec = lambda t: json.dump({'razer': t.cli, 'headers': {}}, open(os.path.join(t.pc.dir, 'fan-defaults.json'), 'w'))
    stands = lambda t: (t.put('razer.state', '0 manual 26 0 manual 26'), open(os.path.join(t.pc.dir, 'rpm'), 'w').write('2600'))
    env = {'FANCURVE_TEST_HANGMS': '10000'}
    back = lambda t: t.calls().rstrip().endswith('fan auto') and not os.path.exists(os.path.join(t.pc.dir, 'rpm')) and not t.record()
    from concurrent.futures import ThreadPoolExecutor

    def one(a):
        how, ms = a
        slow = {'slow': ms}
        if how in ('-RestoreAuto', '-RestoreAuto, a model off the list', '-RestoreAuto, razerVia direct', 'the next start, backend lhm', 'the next start, a model off the list'):
            off = {'pid': '0270'} if 'off' in how else {}
            t = Blade(mk, {'razerVia': 'direct'} if 'direct' in how else {'backend': 'lhm'} if 'lhm' in how else {}, env, cli=True, razer=dict(slow, **off))
            stands(t)
            rec(t)
            t0 = time.time()
            if how.startswith('-R'):
                code = t.pc.run(*['-RestoreAuto']).returncode
                good = code == 0
            else:
                t.pc.start()
                good = t.pc.until(lambda: back(t), 35) is not None
                t.stop(45)
        else:
            t = Blade(mk, {'backend': 'razer'}, env, cli=True, razer=slow if 'razer-cli drove' in how else {})
            t.pc.start()
            drives = (lambda: 'fan rpm' in t.calls()) if 'razer-cli drove' in how else (lambda: t.manual())
            good = t.pc.until(drives, 40) is not None
            t.pc.loop()
            t.pc.set(razer=slow)
            t0 = time.time()
            if 'ended by force' in how:
                kill(t.pc.loop())
                good &= t.pc.until(lambda: 'fan auto' in t.calls(), 32) is not None and t.pc.until(lambda: 'restore-auto: fan back to auto' in t.pc.log(), 5) is not None
                # stopped in the pause of the watcher: the record is there for the next loop, Turn off clears it
                good &= t.stop(60) and t.pc.run('-RestoreAuto').returncode == 0
            else:
                good &= t.stop(60)
        return how, ms, good and back(t), time.time() - t0, t.pc.log()[-300:]
    todo = [(h, ms) for h in ('-RestoreAuto', 'the loop ended by force, razer-cli drove', 'the loop ended by force, the own way drove', 'stopped, the own way drove') for ms in (1200, 2500, 5000)]
    todo += [(h, 2500) for h in ('-RestoreAuto, a model off the list', '-RestoreAuto, razerVia direct', 'the next start, backend lhm', 'the next start, a model off the list', 'stopped, razer-cli drove')]
    with ThreadPoolExecutor(6) as ex:
        for how, ms, good, s, l in ex.map(one, todo):
            ok(good, 'razer, %d ms per call, %s: handed back by razer-cli (%.0f s)%s' % (ms, how, s, '' if good else ' ' + l))
    # a call that never comes back: the end in time, no razer-cli beside it. One that does while the hand-back waits: razer-cli
    for later in (False, True):
        t = Blade(mk, env=env, cli=True, razer={'hang': True})
        stands(t)
        rec(t)
        t0 = time.time()
        p = t.pc.start('-RestoreAuto')
        if later:
            time.sleep(6)
            t.pc.set(razer={'absent': True})
        t.pc.until(lambda: p.poll() is not None, 40)
        s = time.time() - t0
        ok(s < 28 and (p.poll() == 0 and back(t) if later else p.poll() == 1 and t.calls() == '' and t.record()), 'razer hangs, -RestoreAuto, %s (%.0f s)' % ('it comes back after 6 s: razer-cli hands back' if later else 'for good: given up in time, still on record', s))
    # full speed only from a razer-cli that ran and said no: never because it could not be started, whenever the hang ends
    def late(sec):
        t = Blade(mk, env=env, cli=True, razer={'hang': True})
        stands(t)
        rec(t)
        p = t.pc.start('-RestoreAuto')
        time.sleep(sec)
        t.pc.set(razer={})
        t.pc.until(lambda: p.poll() is not None, 40)
        return sec, 'fan rpm' not in t.calls() and (p.poll() == 0 and not t.record() and ('fan auto' in t.calls() or not t.manual()) or p.poll() == 1 and t.record()), '%s, %s' % (p.poll(), t.calls().split('\n'))
    with ThreadPoolExecutor(6) as ex:
        for sec, good, what in ex.map(late, (2, 4, 7, 9, 13, 17)):
            ok(good, 'razer, a hang that ends %d s after -RestoreAuto began: auto, or still on record, never 5000 rpm (%s)' % (sec, what))
    # Turn off while it hangs: in time, whether it began a moment ago or long before, with a razer-cli and without
    def stop(a):
        cli, wait = a
        t = Blade(mk, {'backend': 'razer'}, env, cli=cli)
        t.pc.start()
        t.driven()
        t.pc.set(razer={'hang': True})
        time.sleep(wait)
        t0 = time.time()
        gone = t.stop(50)
        return cli, wait, gone and t.record() and 'fan rpm' not in t.calls(), time.time() - t0
    with ThreadPoolExecutor(4) as ex:
        for cli, wait, good, s in ex.map(stop, ((True, 3), (True, 14), (False, 3), (False, 14))):
            ok(good and s < 18, 'razer hangs for %d s, then Turn off, %s razer-cli: ended after %.0f s, on record' % (wait, 'with' if cli else 'no', s))
    # the other way round: razer-cli hangs, the device answers
    t = Blade(mk, {'razerVia': 'cli', 'pid': '0x028b'}, dict(env, FANCURVE_TEST_RAZERMS='3000'), cli=True)
    stands(t)
    rec(t)
    open(os.path.join(t.pc.dir, 'hang'), 'w').close()
    ok(t.pc.run('-RestoreAuto').returncode == 0 and not t.manual() and not t.record() and not [p for _, p in noted(t.pc.dir, '.pid') if running(p)], 'razer-cli hangs, -RestoreAuto: ended, then handed back by the own way')


@test
def razer_last_speed(mk):
    """onExit "fallback" and -RestoreAuto: the way that hands the fan back sets the last speed, on record or not"""
    def one(a):
        n, c, hw, cli, rec, want = a
        t = Blade(mk, dict({'pid': '0x028b', 'onExit': 'fallback', 'fallbackRpm': 4000}, **c), cli=cli, razer=hw)
        t.put('razer.state', '0 manual 26 0 manual 26')
        if cli:
            open(os.path.join(t.pc.dir, 'rpm'), 'w').write('2600')
        if rec:
            json.dump({'razer': t.cli if cli else None, 'razerDirect': not cli, 'headers': {}}, open(os.path.join(t.pc.dir, 'fan-defaults.json'), 'w'))
        r = t.pc.run('-RestoreAuto').returncode
        good = r == 0 and {'direct': t.rpm() == 4000 and ' fan ' not in t.calls(), 'cli': t.calls().rstrip().endswith('fan rpm 4000') and not any(w.startswith('0d01') for w in t.writes()), 'auto': not t.manual() and 'fan rpm' not in t.calls() and not t.record()}[want]
        return n, rec, good, '%d, %s, %s' % (r, ' '.join(t.state()), t.calls().split('\n'))
    todo = [(n, c, hw, cli, rec, want) for rec in (True, False) for n, c, hw, cli, want in (
        ('no razer-cli', {}, {}, False, 'direct'), ('razer-cli there', {}, {}, True, 'direct'), ('the device far too slow', {}, {'slow': 1200}, True, 'cli'), ('no device', {}, {'absent': True}, True, 'cli'),
        ('razerVia cli', {'razerVia': 'cli'}, {}, True, 'cli'), ('onExit auto', {'onExit': 'auto'}, {}, False, 'auto'))]
    todo += [('a model off the list', {'pid': None}, {'pid': '0270'}, True, True, 'auto'), ('a model off the list, razerVia cli', {'pid': None, 'razerVia': 'cli'}, {'pid': '0270'}, True, True, 'cli auto')]
    from concurrent.futures import ThreadPoolExecutor
    for x in todo[-1:]:
        # razer-cli takes it back here: the device's own state is not its
        t = Blade(mk, dict({'onExit': 'fallback'}, **x[1]), cli=True, razer=x[2])
        json.dump({'razer': t.cli, 'headers': {}}, open(os.path.join(t.pc.dir, 'fan-defaults.json'), 'w'))
        ok(t.pc.run('-RestoreAuto').returncode == 0 and t.calls().rstrip().endswith('fan auto') and not t.record(), 'razer last speed, %s: back in auto, no speed set (%s)' % (x[0], t.calls().split('\n')))
    with ThreadPoolExecutor(5) as ex:
        for n, rec, good, what in ex.map(one, todo[:-1]):
            ok(good, 'razer last speed, %s, %s: as the config says (%s)' % (n, 'on record' if rec else 'no record', what))


@test
def razer_records(mk):
    """a fan an earlier run left on record: handed back by whichever way works, whoever wrote the record"""
    gone = 'C:\\no-such-dir\\razer-cli.exe'
    old, new = {'razer': gone, 'headers': {}}, {'razer': None, 'razerDirect': True, 'headers': {}}
    todo = [('of 2.1.3, its razer-cli gone', old, {}, {}, False), ('of this version', new, {}, {}, False), ('of this version, only razer-cli works now', new, {}, {'absent': True}, True), ('the config says razerVia cli, there is none', new, {'razerVia': 'cli'}, {}, False),
            ('another laptop', old, {}, {'pid': '0270'}, False), ('backend lhm by now', old, {'backend': 'lhm'}, {}, False)]
    for how in ('-RestoreAuto', 'the next start'):
        ts = []
        for n, r, c, hw, cli in todo:
            t = Blade(mk, c, cli=cli, razer=hw)
            t.put('razer.state', '4 manual 26 4 manual 26')
            if cli:
                open(os.path.join(t.pc.dir, 'rpm'), 'w').write('2600')
            json.dump(r, open(os.path.join(t.pc.dir, 'fan-defaults.json'), 'w'))
            ts.append((n, cli, t))
        if how == '-RestoreAuto':
            for n, cli, t in ts:
                x = t.pc.run('-RestoreAuto').returncode
                back = not os.path.exists(os.path.join(t.pc.dir, 'rpm')) if cli else t.state()[:2] == ['4', 'auto'] and t.state()[4] == 'auto'
                ok(x == 0 and back and not t.record(), 'razer record %s, %s: handed back, the record gone (%d, %s)' % (n, how, x, ' '.join(t.state())))
            continue
        for _, _, t in ts:
            t.pc.start()
        for n, cli, t in ts:
            if n.startswith(('another', 'backend')):
                ok(t.pc.until(lambda: 'the razer fan is back in auto' in t.pc.log(), 15) is not None and not t.manual() and not t.record(), 'razer record %s, %s: handed back, then left alone' % (n, how))
            elif cli:
                ok(t.pc.until(lambda: 'fan rpm' in t.calls(), 40) is not None, 'razer record %s, %s: driven on' % (n, how))
            elif 'razerVia' not in n:
                ok(t.pc.until(lambda: t.rpm() == 3000, 15) is not None and t.state()[0] == '4', 'razer record %s, %s: driven on' % (n, how))
            t.stop(40)
            ok(not t.manual() if not cli else not os.path.exists(os.path.join(t.pc.dir, 'rpm')), 'razer record %s, %s: stopped, the fan in auto' % (n, how))


@test
def razer_fan_wear(mk):
    """the check of a fan that gets slower works on the real speed: the slower fan of the two, at the speed set"""
    # nothing learned: the speed set stays the one of the curve
    t = Blade(mk, {'learning': False}, razer={'real': [2600, 2900]})
    t.pc.start()
    base = lambda: rd(os.path.join(t.pc.dir, 'fan-health.json')).get('base') or {}
    # 2 min after the start and half a minute of a steady speed, then the first sample; the file is complete after a stop
    time.sleep(170)
    ok(t.stop() and 'reports no rpm back' not in t.pc.log(), 'razer fan wear: never called a fan without a reading')
    b = base().get('fan-wear|fan|3000') or {}
    ok(b.get('n') and b['sy'] == 2600 * b['n'] and b['su'] == 3000 * b['n'], 'razer fan wear: 2600 rpm read at 3000 set (%s)' % (b or list(base())))


@test
def razer_info(mk):
    """-RazerInfo reads and writes nothing, on disk neither"""
    t = Blade(mk, razer={'power': [4, 4], 'real': [2700, 2900]})
    files = lambda: sorted(os.listdir(t.pc.dir))
    was = files()
    r = t.pc.run('-RazerInfo')
    ok(r.returncode == 0 and all(x in r.stdout for x in ('RZ09-0423NEG3', '1532:028b, Razer Blade 17 (2022)', 'power mode and fan: 4 (custom), auto', 'Zone 1: real speed: 2700 rpm', 'Zone 2: real speed: 2900 rpm', 'Answers: 6 of 6', ' ms')), 'razer info: device, modes, speeds, times (%s)' % r.stdout)
    ok(not t.writes() and files() == was, 'razer info: nothing written (%s)' % files())
    for n, hw, says in [('another PC', dict(maker='Dell Inc.'), 'no Razer laptop'), ('no device', dict(razer={'absent': True}), 'Device: none'), ('another laptop', dict(razer={'pid': '0270'}), 'a model nobody tried yet'),
                        ('another laptop that does not tell its speed', dict(razer=NO_REAL), 'The fans can be driven without the real speed, with "Let this app drive the fans"')]:
        t = Blade(mk, **hw)
        r = t.pc.run('-RazerInfo')
        ok(r.returncode == (0 if n.startswith('another laptop') else 1) and says in r.stdout and not t.writes(), 'razer info, %s: says so (%d)' % (n, r.returncode))


def main():
    global bad
    ap = argparse.ArgumentParser()
    ap.add_argument('--exe', required=True)
    ap.add_argument('--only', default='')
    a = ap.parse_args()
    threading.Thread(target=watch_the_clock, daemon=True).start()
    # up to three times, but only while something held this program up: a failure without that is one at once
    for t, n in [(t, n) for t in tests if re.search(a.only, t.__name__) for n in (1, 2, 3)]:
        if n > 1 and not again:
            continue
        pcs, held, t0 = [], still[0], time.time()

        def mk(cfg=None, env=None):
            pcs.append(Pc(os.path.abspath(a.exe), cfg, env))
            return pcs[-1]
        mk.exe = os.path.abspath(a.exe)
        was = bad
        try:
            t(mk)
        except Exception as e:
            ok(False, '%s: %r' % (t.__name__, e))
        # the hold may end after the check it spoiled
        time.sleep(0.3 if bad > was else 0)
        again = bad > was and still[0] > held and n < 3
        for p in pcs if bad > was and not again else []:
            # why: what the watcher of that PC had to do
            # "stop:" too: a loop whose watcher was ended from outside hands the fans back and ends as well, and that is no
            # line of the watcher
            print('     log: ' + ' | '.join(l[11:160] for l in p.log().splitlines() if 'watcher:' in l or ' error' in l or ' stop:' in l)[:1500] + (' (watcher ended with %s)' % p.p.poll() if hasattr(p, 'p') and p.p.poll() is not None else ''))
        for p in pcs:
            # the loops too, and time to be gone on a busy PC
            if hasattr(p, 'p'):
                p.loop()
            p.end()
            if p.until(lambda: not p.left(), 5) is None:
                ok(False, '%s: a process is left' % t.__name__)
        for x in red:
            print(('HELD ' if again else 'FAIL ') + x)
        red.clear()
        if again:
            bad = was
            print('AGAIN %s: this test program was held up for %.1f s meanwhile' % (t.__name__, still[0] - held))
        print('     %s: %.0f s' % (t.__name__, time.time() - t0), flush=True)
    print('%d failed' % bad)
    return 1 if bad else 0


if __name__ == '__main__':
    sys.exit(main())
