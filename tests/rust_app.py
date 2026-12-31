"""Tests of the Rust tray and window on a desktop of their own that is never shown: menu commands, clicks, closing,
parts ended at a bad moment, repeated open and close; processes, handles, threads and memory are counted. Every start
works on a temp config, a task name that does not exist and a test Run key, so nothing of an installed copy is touched.

  py -3 tests/rust_app.py --exe <FanCurveApp.exe> [--only <text>]      exit 0 = all pass
"""
import argparse, ctypes, ctypes.wintypes as W, json, os, re, shutil, subprocess, sys, tempfile, time, uuid

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from rust_faults import OWN, children, k32, kill, own, running, usage

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
u32 = ctypes.WinDLL('user32', use_last_error=True)
gdi = ctypes.WinDLL('gdi32')
u32.SetProcessDpiAwarenessContext(ctypes.c_void_p(-4))
u32.CreateDesktopW.restype = W.HANDLE
u32.CreateDesktopW.argtypes = [W.LPCWSTR, ctypes.c_void_p, ctypes.c_void_p, W.DWORD, W.DWORD, ctypes.c_void_p]
u32.PostMessageW.argtypes = [W.HWND, W.UINT, W.WPARAM, W.LPARAM]
u32.GetDC.restype = gdi.CreateCompatibleDC.restype = gdi.CreateDIBSection.restype = gdi.SelectObject.restype = W.HANDLE
EACH = ctypes.WINFUNCTYPE(W.BOOL, W.HWND, W.LPARAM)
WM_CLOSE, WM_COMMAND, WM_HOTKEY = 0x10, 0x111, 0x312
OPEN, ON, OFF, LEARN, EXIT, AUTO, PROFILE = 1, 2, 3, 4, 5, 99, 100


class SI(ctypes.Structure):
    _fields_ = [('cb', W.DWORD), ('r', W.LPWSTR), ('desktop', W.LPWSTR), ('title', W.LPWSTR), ('x', W.DWORD * 7), ('flags', W.DWORD), ('show', W.WORD), ('cb2', W.WORD), ('r2', ctypes.c_void_p), ('i', W.HANDLE), ('o', W.HANDLE), ('e', W.HANDLE)]


class PI(ctypes.Structure):
    _fields_ = [('p', W.HANDLE), ('t', W.HANDLE), ('pid', W.DWORD), ('tid', W.DWORD)]


class App:
    """one tray with its window, on the hidden desktop"""

    def __init__(self, exe, desk, args=(), task=None):
        self.exe, self.desk = exe, desk
        self.dir = task.dir if task else tempfile.mkdtemp(prefix='fancurve-app-')
        self.cfg = os.path.join(self.dir, 'fan-curve.json')
        if not task:
            shutil.copy(os.path.join(ROOT, 'fan-curve.example.json'), self.cfg)
        self.id = uuid.uuid4().hex[:8]
        self.env = dict(os.environ, FANCURVE_TEST_APP=self.id, FANCURVE_TEST_TASK='FanCurveTest-' + self.id, FANCURVE_TEST_MUTEX=self.id, FANCURVE_UPDATE_FEED=os.path.join(self.dir, 'feed.json'))
        if task:
            self.env.update(task.env, FANCURVE_TEST_APP=self.id)
        open(self.env['FANCURVE_UPDATE_FEED'], 'w').write('{"tag_name": "v0.0.1", "assets": []}')
        self.pids = set()
        self.pid = self.start(*args)

    def start(self, *args):
        return self.launch([self.exe, '--config', self.cfg, '--run-key=Software\\FanCurveAppTest\\' + self.id] + list(args))

    def launch(self, argv):
        cl = subprocess.list2cmdline(argv)
        si, pi = SI(), PI()
        si.cb, si.desktop = ctypes.sizeof(si), 'WinSta0\\' + self.desk
        env = ctypes.create_unicode_buffer('\0'.join('%s=%s' % x for x in self.env.items()) + '\0\0')
        if not k32.CreateProcessW(None, ctypes.create_unicode_buffer(cl), None, None, False, 0x400 | 0x08000000, env, self.dir, ctypes.byref(si), ctypes.byref(pi)):
            raise ctypes.WinError(ctypes.get_last_error())
        OWN[pi.pid] = pi.p
        k32.CloseHandle(W.HANDLE(pi.t))
        self.pids.add(pi.pid)
        return pi.pid

    def windows(self, pid, visible=False):
        v = []

        def one(h, _):
            p = W.DWORD()
            u32.GetWindowThreadProcessId(h, ctypes.byref(p))
            if p.value == pid and (not visible or u32.IsWindowVisible(h)):
                b = ctypes.create_unicode_buffer(200)
                u32.GetWindowTextW(h, b, 200)
                v.append((h, b.value))
            return True
        u32.EnumWindows(EACH(one), 0)
        return v

    def tray(self):
        return next((h for h, t in self.windows(self.pid) if t == 'Fan curve tray'), None)

    def child(self):
        c = children(self.pid, self.exe)
        self.pids.update(c)
        return c[0] if c else None

    def win(self):
        c = self.child()
        return next((h for h, t in self.windows(c, True) if t == 'Fan curve'), None) if c else None

    def do(self, cmd):
        u32.PostMessageW(self.tray(), WM_COMMAND, cmd, 0)

    def until(self, f, sec=20):
        t0 = time.time()
        while time.time() - t0 < sec:
            if f():
                return True
            time.sleep(0.05)
        return False

    def alive(self, pid):
        return running(pid)

    def control(self):
        try:
            return json.load(open(os.path.join(self.dir, 'fan-control.json'), encoding='utf-8-sig'))
        except (OSError, ValueError):
            return {}

    def config(self):
        return json.load(open(self.cfg, encoding='utf-8-sig'))

    def open(self):
        self.do(OPEN)
        return self.until(self.win)

    def key(self, vk):
        """a key press; the mouse cannot be played here: Windows reports the real pointer as outside after each move"""
        h = self.win()
        u32.PostMessageW(h, 0x100, vk, 1 | u32.MapVirtualKeyW(vk, 0) << 16)
        u32.PostMessageW(h, 0x101, vk, 1 | u32.MapVirtualKeyW(vk, 0) << 16 | 3 << 30)
        time.sleep(0.12)

    def picture(self, path):
        """what the window drew, for a look at it (needs Pillow)"""
        from PIL import Image
        h, r = self.win(), W.RECT()
        u32.GetClientRect(h, ctypes.byref(r))
        dc = W.HANDLE(u32.GetDC(h))
        m = W.HANDLE(gdi.CreateCompatibleDC(dc))
        bi = (ctypes.c_uint32 * 10)(40, r.right, (-r.bottom) & 0xffffffff, 1 | 32 << 16)
        bits = ctypes.c_void_p()
        b = W.HANDLE(gdi.CreateDIBSection(dc, bi, 0, ctypes.byref(bits), None, 0))
        gdi.SelectObject(m, b)
        gdi.BitBlt(m, 0, 0, r.right, r.bottom, dc, 0, 0, 0xCC0020)
        im = Image.frombuffer('RGB', (r.right, r.bottom), ctypes.string_at(bits, r.right * r.bottom * 4), 'raw', 'BGRX', 0, 1)
        gdi.DeleteDC(m)
        gdi.DeleteObject(b)
        u32.ReleaseDC(h, dc)
        if path:
            im.save(path)
        return im

    def end(self):
        left = [p for p in self.pids if self.alive(p)]
        for p in left:
            kill(p)
        for _ in range(30):
            try:
                shutil.rmtree(self.dir)
                break
            except OSError:
                time.sleep(0.1)


class FakeTask:
    """a folder in place of the scheduled task (FANCURVE_TEST_TASKDIR), the program copied beside its config: that config
    is the one the task runs with. log.txt holds every stop and start with the process that did it"""

    def __init__(self, exe, state='Running', **files):
        self.dir = tempfile.mkdtemp(prefix='fancurve-task-')
        self.exe = os.path.join(self.dir, 'FanCurveApp.exe')
        shutil.copy(exe, self.exe)
        shutil.copy(os.path.join(ROOT, 'fan-curve.example.json'), os.path.join(self.dir, 'fan-curve.json'))
        for n, v in dict(files, state=state).items():
            open(os.path.join(self.dir, n + ('.txt' if n == 'state' else '')), 'w').write(v)
        self.id = uuid.uuid4().hex[:8]
        self.env = dict(os.environ, FANCURVE_TEST_TASKDIR=self.dir, FANCURVE_TEST_TASK='FanCurveTest-' + self.id, FANCURVE_TEST_MUTEX=self.id, FANCURVE_TEST_APP=self.id)
        self.ps = []
        self.lock = None

    def cli(self, *a):
        self.rows()
        self.ps.append(subprocess.Popen([self.exe, '--task'] + list(a), env=self.env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, creationflags=0x08000000))
        own(self.ps[-1].pid)
        return self.ps[-1]

    def hold(self, on):
        """the fan program that was just stopped still holds its lock: a restart waits between stop and start"""
        k32.CreateMutexW.restype = W.HANDLE
        if on:
            self.lock = W.HANDLE(k32.CreateMutexW(None, False, 'Global\\FanCurveTest-' + self.id))
        elif self.lock:
            k32.CloseHandle(self.lock)
            self.lock = None

    def rows(self):
        try:
            v = [x.split(' ', 1) for x in open(os.path.join(self.dir, 'log.txt')).read().splitlines()]
        except OSError:
            return []
        # taken in while they run; only what was started from the copy in this folder
        for x in v:
            own(int(x[0]), exe=self.exe)
        return v

    acts = lambda s: [x[1] for x in s.rows()]
    state = lambda s: open(os.path.join(s.dir, 'state.txt')).read()

    def until(self, f, sec):
        t0 = time.time()
        while time.time() - t0 < sec:
            if f():
                return True
            time.sleep(0.05)
        return False

    def left(self):
        """the programs started from the copy in this folder that still run"""
        me = {p.pid for p in self.ps} | {int(x[0]) for x in self.rows() if int(x[0]) in OWN}
        me |= {c for p in list(me) for c in children(p, self.exe)}
        return [p for p in me if running(p)]

    def end(self):
        self.hold(False)
        for p in self.left():
            kill(p)
        for _ in range(30):
            try:
                shutil.rmtree(self.dir)
                break
            except OSError:
                time.sleep(0.1)


tests, bad = [], 0


def test(f):
    tests.append(f)
    return f


def ok(c, what):
    global bad
    print(('PASS ' if c else 'FAIL ') + what, flush=True)
    bad += not c
    return c


mb = lambda b: b / 1048576


@test
def tray_alone(mk):
    a = mk('--tray')
    ok(a.until(a.tray), 'tray: it starts')
    time.sleep(6)
    u = usage(a.pid)
    ok(a.child() is None and not a.windows(a.pid, True), 'tray only: no window process, no visible window')
    ok(mb(u[0]) < 10, 'tray only: %.1f MB private (target under 10), %d handles, %d threads' % (mb(u[0]), u[2], u[3]))
    before = open(a.cfg, 'rb').read()
    a.do(PROFILE + 0)
    ok(a.until(lambda: a.control().get('pin') == 'Quiet', 5), 'menu, a profile: pinned in fan-control.json')
    u32.PostMessageW(a.tray(), WM_HOTKEY, 0x0AFC, 0)
    ok(a.until(lambda: a.control().get('pin') == 'Balanced', 5), 'hotkey: the next profile is pinned')
    a.do(AUTO)
    ok(a.until(lambda: a.control().get('pin') is None, 5), 'menu, Auto: the pin is gone')
    a.do(LEARN)
    ok(a.until(lambda: a.control().get('learning') is False, 5), 'menu, Adjust on the fly: off')
    a.do(LEARN)
    ok(a.until(lambda: a.control().get('learning') is True, 5), 'menu, Adjust on the fly: on again')
    a.do(ON)
    a.do(OFF)
    time.sleep(3)
    ok(a.alive(a.pid) and open(a.cfg, 'rb').read() == before, 'on and off without a scheduled task: said, nothing breaks, the config bytes unchanged')
    a.do(EXIT)
    ok(a.until(lambda: not a.alive(a.pid), 10), 'Exit: the tray ends')


@test
def window(mk):
    a = mk('--tray')
    a.until(a.tray)
    ok(a.open(), 'Open: a visible window')
    time.sleep(4)
    u = usage(a.child())
    ok(mb(u[0]) < 60, 'window open: %.1f MB private, %.1f MB working set (target under 60), %d handles, %d threads' % (mb(u[0]), mb(u[1]), u[2], u[3]))
    if a.shots:
        a.picture(a.shots + '/live-window.png')
    im = a.picture(None)
    ok(len(im.resize((60, 40)).getcolors(9999)) > 20, 'the window shows a page, not one colour')
    # Tab to a button, Space presses it: Settings and the power button first, then Auto, Quiet ...
    n = next((n for n in range(1, 9) if (a.key(9), a.key(0x20) if n > 2 else None, a.control().get('pin'))[2]), None)
    ok(a.until(lambda: a.control().get('pin') == 'Quiet', 3), 'Tab and Space reach Quiet and pin it (stop %s)' % n)
    second = a.start()
    ok(a.until(lambda: not a.alive(second), 10) and a.alive(a.pid), 'a second start ends by itself, the first stays')
    u32.PostMessageW(a.win(), WM_CLOSE, 0, 0)
    ok(a.until(lambda: a.child() is None, 5) and a.alive(a.pid), 'closed: the window process is gone, the tray stays')


@test
def window_gets_narrower(mk):
    """a picture that is due between a new size and the next page: it was drawn from the page of the old size, and that broke the window"""
    os.environ['FANCURVE_TEST_SCREEN'] = '1'
    try:
        a = mk('--tray')
    finally:
        del os.environ['FANCURVE_TEST_SCREEN']

    def report():
        # shapes move only for a speed that was read just now
        f = {'name': 'CPU Fan', 'role': 'case', 'rpm': 1200, 'pct': 50, 'mode': 'software', 'source': ['cpu'], 'sourceTemp': 60, 'curve': [[40, 26], [88, 100]]}
        s = {'version': 1, 'at': time.strftime('%Y-%m-%dT%H:%M:%S'), 'headers': [f], 'cpuPowerW': 60, 'temps': [{'key': 'cpu', 'name': 'CPU', 'value': 60}], 'health': []}
        json.dump(s, open(os.path.join(a.dir, 'fan-status.json'), 'w'))
    report()
    a.until(a.tray)
    a.open()
    time.sleep(2)
    h, pid, r = a.win(), a.child(), W.RECT()
    u32.GetWindowRect(W.HWND(h), ctypes.byref(r))
    x = usage(pid)
    n = 0
    while n < 60 and a.alive(pid):
        u32.SetWindowPos(W.HWND(h), None, 0, 0, r.right - r.left - n % 2 * 300, r.bottom - r.top - n % 3 * 100, 0x4016)
        time.sleep(0.15)
        n += 1
        if n % 20 == 0:
            report()
    time.sleep(1)
    y = usage(pid) if a.alive(pid) else None
    time.sleep(2)
    z = usage(pid) if a.alive(pid) else None
    lives = bool(y and z and u32.SendMessageTimeoutW(W.HWND(h), 0, 0, 0, 2, 2000, ctypes.byref(ctypes.c_size_t())))
    ok(lives and z[4] - y[4] < 1, 'narrower and wider %d times while shapes move: the window answers%s' % (n, ', %.0f%% of one core after it' % ((z[4] - y[4]) / 2 * 100) if y and z else ' no more, it has ended'))


@test
def restart_outlives_its_window(mk):
    """steer of 2026-12-24: the restart of the fan task finishes although its window or command is ended by force"""
    t = mk.task(stophangs='', deaf='')
    hung, t0 = t.cli('restart'), time.time()
    t.until(lambda: 'end' in t.acts(), 25)
    hung.kill()
    a = mk.task()
    a.hold(True)
    p = a.cli('restart')
    ok(a.until(lambda: a.acts() == ['stop'], 20) and a.state() == 'Ready' and p.poll() is None, 'restart: the task is stopped, the start waits')
    p.kill()
    time.sleep(0.7)
    a.hold(False)
    ok(a.until(lambda: a.acts() == ['stop', 'start'], 20) and a.state() == 'Running', 'the command is ended by force there: the task is started again (%s)' % a.acts())
    ok(a.until(lambda: not a.left(), 10), 'and the helper ends by itself')
    b = mk.task()
    s = b.cli('restart').communicate(timeout=60)[0]
    ok(b.acts() == ['stop', 'start'] and 'Running' in s and not b.left(), 'restart in peace: stop, start, once; it says so (%s)' % s.strip())
    c = mk.task(startfails='2')
    s = c.cli('finish-restart-running').communicate(timeout=60)[0]
    ok(c.acts() == ['stop', 'start refused', 'start refused', 'start'], 'a start refused twice is tried again (%s)' % c.acts())
    # refused for longer, a stop that lands late, refused for good: the whole limit is used, and the last call is a start
    many, late, never = mk.task(startfails='8'), mk.task(deaf='', latestop='38'), mk.task(startfails='999')
    w = [x.cli('finish-restart-running') for x in (many, late, never)]
    t1 = time.time()
    s = w[0].communicate(timeout=60)[0]
    ok(many.state() == 'Running' and many.acts().count('start refused') == 8 and s.strip() == 'Running', 'a start refused 8 times: started in the end (%.0f s)' % (time.time() - t1))
    w[1].communicate(timeout=120)
    ok(late.state() == 'Running' and late.acts() == ['end', 'start'], 'a stop that lands after 53 s: the task is started again (%s, %.0f s)' % (late.acts(), time.time() - t1))
    s = w[2].communicate(timeout=160)[0]
    n = never.acts().count('start refused')
    ok(n > 15 and never.acts()[-1] == 'start refused' and s.startswith('Error') and time.time() - t1 > 55, 'refused for good: %d tries in %.0f s, then said: %s' % (n, time.time() - t1, s.strip()))
    for st in ('Ready', 'Disabled'):
        d = mk.task(state=st)
        d.cli('finish-restart-running').communicate(timeout=60)
        ok(not d.acts() and d.state() == st, 'the restart of Save leaves a task that is off as it is (%s)' % st)
    e = mk.task()
    e.hold(True)
    p = e.cli('restart')
    e.until(lambda: e.acts() == ['stop'], 20)
    p.kill()
    q = e.cli('stop')
    time.sleep(1.5)
    e.hold(False)
    q.communicate(timeout=60)
    ok(e.acts() == ['stop', 'start', 'stop'] and e.state() == 'Ready', 'turned off during a restart: off in the end (%s)' % e.acts())
    # two at once: one after the other
    f = mk.task()
    x, y = f.cli('restart'), f.cli('restart')
    x.communicate(timeout=90)
    y.communicate(timeout=90)
    ok(f.acts() == ['stop', 'start'] * 2, 'two restarts at once: one after the other (%s)' % f.acts())
    t.until(lambda: not t.left(), max(1, 75 - (time.time() - t0)))
    ok(t.acts() == ['end', 'start'] and t.state() == 'Running' and not t.left(), 'a stop that hangs in Windows: the task is started all the same, the helper ends itself (%s, %.0f s)' % (t.acts(), time.time() - t0))


CLICK = r"""param($hwnd, $names)
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
$A = [System.Windows.Automation.AutomationElement]
foreach ($n in $names.Split('|')) {
    $e = $null
    for ($i = 0; $i -lt 60 -and -not $e; $i++) {
        $e = $A::FromHandle([IntPtr][long]$hwnd).FindFirst('Descendants', (New-Object System.Windows.Automation.PropertyCondition($A::NameProperty, $n)))
        if (-not $e -or -not $e.Current.IsEnabled) { $e = $null; [Threading.Thread]::Sleep(100) }
    }
    if (-not $e) { exit 3 }
    $p = $null
    if ($e.TryGetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern, [ref]$p)) { $p.Invoke() }
    elseif ($e.TryGetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern, [ref]$p)) { $p.Toggle() }
    elseif ($e.TryGetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern, [ref]$p)) { $p.Select() }
    else { exit 4 }
    [Threading.Thread]::Sleep(300)
}
"""


@test
def save_then_window_killed(mk):
    """the same from the real window: a changed setting, Save, the window (then the tray) ended by force in the middle"""
    for who in ('window', 'tray'):
        t = mk.task()
        a = mk.at(t)
        a.until(a.tray)
        a.open()
        t.hold(True)
        ps = os.path.join(t.dir, 'click.ps1')
        open(ps, 'w').write(CLICK)
        was = a.config().get('boostRpm')
        c = a.launch(['powershell.exe', '-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', ps, str(a.win()), 'Settings|Advanced|Boost (rpm): more|Save'])
        pid = a.child()
        ok(a.until(lambda: t.acts() == ['stop'], 90) and a.config().get('boostRpm') != was, 'Save in the window restarts the task (%s, boost %s rpm)' % (t.acts(), a.config().get('boostRpm')))
        a.until(lambda: not running(c), 10)
        kill(pid if who == 'window' else a.pid)
        ok(a.until(lambda: not a.alive(pid), 5) and t.state() == 'Ready', 'the %s is ended by force between stop and start' % who)
        time.sleep(0.7)
        t.hold(False)
        ok(t.until(lambda: t.acts() == ['stop', 'start'], 20) and t.state() == 'Running', 'the task is started again (%s)' % t.acts())
        h = {int(x[0]) for x in t.rows()}
        ok(a.until(lambda: not [p for p in h if a.alive(p)], 10), 'and the helper ends by itself')


@test
def exit_with_window(mk):
    a = mk('--tray')
    a.until(a.tray)
    a.open()
    pid = a.child()
    a.do(EXIT)
    ok(a.until(lambda: not a.alive(a.pid) and not a.alive(pid), 10), 'Exit with the window open: both end')


@test
def window_killed(mk):
    a = mk('--tray')
    a.until(a.tray)
    a.open()
    pid = a.child()
    kill(pid)
    ok(a.until(lambda: a.child() is None, 5) and a.alive(a.pid), 'window killed: the tray lives')
    time.sleep(3.5)
    a.do(OPEN)
    ok(a.until(a.win, 15) and a.child() != pid, 'and opens a new one')


@test
def tray_killed(mk):
    a = mk('--tray')
    a.until(a.tray)
    a.open()
    pid = a.child()
    kill(a.pid)
    ok(a.until(lambda: not a.alive(pid), 5), 'tray killed: the window ends with it')
    b = a.start('--tray')
    a.pid = b
    ok(a.until(a.tray, 10), 'and the tray starts again')


@test
def window_hangs(mk):
    for when, wait in (('while it opens', 0), ('later', 3)):
        hang(mk, when, wait)


def hang(mk, when, wait):
    a = mk('--tray')
    a.until(a.tray)
    a.open()
    time.sleep(wait)
    pid = a.child()
    h = W.HANDLE(k32.OpenProcess(0x800, False, pid))
    ctypes.WinDLL('ntdll').NtSuspendProcess(h)
    k32.CloseHandle(h)
    t0 = time.time()
    ok(a.until(lambda: not a.alive(pid), 40) and a.alive(a.pid), 'window hangs %s: ended by the tray after %.0f s' % (when, time.time() - t0))
    time.sleep(3)
    a.do(OPEN)
    ok(a.until(a.win, 15) and a.child() != pid, 'and opens again')


@test
def no_growth(mk):
    a = mk('--tray')
    a.until(a.tray)
    v = []
    for i in range(12):
        if not ok(a.open(), 'round %d: open' % (i + 1)) if i in (0, 11) else not a.open():
            ok(False, 'round %d did not open' % (i + 1))
            return
        time.sleep(0.3)
        u32.PostMessageW(a.win(), WM_CLOSE, 0, 0)
        if not a.until(lambda: a.child() is None, 8):
            ok(False, 'round %d did not close' % (i + 1))
            return
        time.sleep(3.2)
        v.append(usage(a.pid))
    f, l = v[3], v[-1]
    ok(l[2] <= f[2] + 3 and l[3] <= f[3] + 1 and mb(l[0]) < mb(f[0]) + 0.7, '12 times open and close: tray handles %d -> %d, threads %d -> %d, private %.2f -> %.2f MB (round 4 to 12)' % (f[2], l[2], f[3], l[3], mb(f[0]), mb(l[0])))
    a.open()
    time.sleep(12)
    c = a.child()
    x = usage(c)
    time.sleep(45)
    y = usage(c)
    ok(y[2] <= x[2] + 4 and y[3] <= x[3] + 2 and mb(y[0]) < mb(x[0]) + 2, 'window open for a minute: handles %d -> %d, threads %d -> %d, private %.1f -> %.1f MB, %.2f%% of one core' % (x[2], y[2], x[3], y[3], mb(x[0]), mb(y[0]), (y[4] - x[4]) / 45 * 100))


@test
def paceline_plugin(mk):
    import http.server, threading
    got, exe, d = [], mk.exe, tempfile.mkdtemp(prefix='fancurve-plugin-')

    class Bus(http.server.BaseHTTPRequestHandler):
        """the checks of Paceline's own bus: the header, the host, the path"""
        def do_POST(self):
            b = json.loads(self.rfile.read(int(self.headers['Content-Length'])))
            good = self.path == '/publish' and self.headers.get('X-Paceline') and self.headers.get('Host', '').startswith('127.0.0.1')
            got.append(b if good else None)
            self.send_response(200 if good else 403)
            self.end_headers()
            self.wfile.write(b'{"ok":true}')

        def log_message(self, *a):
            pass
    bus = http.server.HTTPServer(('127.0.0.1', 0), Bus)
    threading.Thread(target=bus.serve_forever, daemon=True).start()
    now = time.strftime('%Y-%m-%dT%H:%M:%S')
    json.dump({'at': now, 'headers': [{'name': 'System Fan #1', 'role': 'case', 'rpm': 900, 'mode': 'software'}], 'temps': [{'key': 'cpu', 'value': 61.25}], 'health': []}, open(os.path.join(d, 'fan-status.json'), 'w'))
    run = lambda env, **k: subprocess.Popen([exe, '--plugin', '--config', os.path.join(d, 'fan-curve.json')], env=dict(os.environ, **env), creationflags=0x08000000, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    hub = lambda: subprocess.Popen([sys.executable, '-c', 'import time; time.sleep(600)'], creationflags=0x08000000)
    ps = []
    try:
        ok(run({'PACELINE_BUS_PORT': '', 'PACELINE_HUB_PID': ''}).wait(10) == 2, 'plugin started by hand: says who starts it, exit 2, nothing left running')
        h = hub()
        p = run({'PACELINE_BUS_PORT': str(bus.server_port), 'PACELINE_HUB_PID': str(h.pid)})
        ps += [h, p]
        t0 = time.time()
        while len(got) < 2 and time.time() - t0 < 15:
            time.sleep(0.1)
        s = (got[-1] or {}).get('signals', {}) if got else {}
        ok(len(got) >= 2 and s.get('temps.cpu') in (61.2, 61.3) and s.get('fans.speeds') == {'System Fan #1': 900} and s.get('fans.app_running') is True and got[-1]['pid'] == p.pid, 'plugin publishes on the bus every 5 s: %s' % json.dumps(s))
        u = usage(p.pid)
        ok(mb(u[0]) < 10, 'plugin: %.1f MB private, %d handles' % (mb(u[0]), u[2]))
        h.kill()
        t0 = time.time()
        ok(p.wait(5) == 0, 'Paceline gone: the plugin ends by itself after %.1f s' % (time.time() - t0))
        # a bus that takes the call and never answers
        dead = __import__('socket').create_server(('127.0.0.1', 0))
        h = hub()
        p = run({'PACELINE_BUS_PORT': str(dead.getsockname()[1]), 'PACELINE_HUB_PID': str(h.pid)})
        ps += [h, p]
        time.sleep(7)
        alive = p.poll() is None
        h.kill()
        ok(alive and p.wait(5) == 0, 'a bus that never answers: the plugin goes on, and ends with Paceline')
        dead.close()
    finally:
        for x in ps:
            if x.poll() is None:
                x.kill()
        bus.shutdown()
        shutil.rmtree(d, ignore_errors=True)


@test
def idle(mk):
    a = mk('--tray')
    a.until(a.tray)
    time.sleep(8)
    x = usage(a.pid)
    time.sleep(40)
    y = usage(a.pid)
    ok((y[4] - x[4]) / 40 < 0.005, 'tray alone for 40 s: %.3f%% of one core' % ((y[4] - x[4]) / 40 * 100))


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument('--exe', required=True)
    ap.add_argument('--only', default='')
    ap.add_argument('--shots', help='a folder for pictures of the live window')
    a = ap.parse_args()
    name = 'fancurve-test-%d' % os.getpid()
    d = W.HANDLE(u32.CreateDesktopW(name, None, None, 0, 0x10000000, None))
    if not d or not u32.SetThreadDesktop(d):
        print('no hidden desktop: %s' % ctypes.WinError(ctypes.get_last_error()))
        return 1
    for t in tests:
        if not re.search(a.only, t.__name__):
            continue
        apps = []

        def mk(*args):
            apps.append(App(os.path.abspath(a.exe), name, args))
            apps[-1].shots = a.shots
            return apps[-1]

        def task(**k):
            apps.append(FakeTask(os.path.abspath(a.exe), **k))
            return apps[-1]

        def at(t):
            """a tray of the program in the folder of that stand-in task"""
            x = App(t.exe, name, ('--tray',), task=t)
            apps.append(x)
            x.shots = a.shots
            return x
        mk.task, mk.at = task, at
        mk.exe = os.path.abspath(a.exe)
        print('-- ' + t.__name__, flush=True)
        try:
            t(mk)
        except Exception as e:
            ok(False, '%s broke: %r' % (t.__name__, e))
        finally:
            for x in apps:
                x.end()
    import winreg
    try:
        k = winreg.OpenKey(winreg.HKEY_CURRENT_USER, r'Software\FanCurveAppTest', 0, winreg.KEY_ALL_ACCESS)
        while winreg.QueryInfoKey(k)[0]:
            winreg.DeleteKey(k, winreg.EnumKey(k, 0))
        winreg.CloseKey(k)
        winreg.DeleteKey(winreg.HKEY_CURRENT_USER, r'Software\FanCurveAppTest')
    except OSError:
        pass
    print('%d failure(s)' % bad)
    return 1 if bad else 0


if __name__ == '__main__':
    sys.exit(main())
