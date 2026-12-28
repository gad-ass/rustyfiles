"""Ctrl+G w oknach Zapisz Windows: czy pasek adresu jest caly i czy okno idzie do folderu. Samodzielny skrypt (sam Python, bez dodatkow).

  python proba_okien_V02.py <rustyfiles.exe> [ile=10] [zdjecie.png] [litera]

litera (np. T): trzecie miejsce, KORZEN pustego dysku. Skrypt sam robi go poleceniem subst z pustego folderu i sam zdejmuje; tylko na czystej
maszynie (GitHub), bo dysk widac w calym systemie. W kazdym oknie dopisuje litere do nazwy i sprawdza, czy zostala.

Otwiera po <ile> okien Zapisz w folderze zwyklym i w pustym (wlasny nowy folder w %TEMP%), kaze kazdemu isc do trzeciego folderu
(rustyfiles.exe --dialog-jump) i zamyka je. Zamyka tylko okna, ktore sam otworzyl. Nic nie zapisuje, folderu proby nie kasuje.
UWAGA: okna pokazuja sie na biezacym pulpicie i biora klawiature. Nie na komputerze, przy ktorym ktos siedzi.
Kody: 10 jest na miejscu, 11 poproszone i nie poszlo, 12 bez pola adresu, 13 ktos pisze, 14 inne okno z przodu, 15 nie odpowiada, 16 klawisze wcisniete."""
import collections, ctypes as C, ctypes.wintypes as W, os, subprocess, sys, tempfile, time
u = C.WinDLL('user32'); NO_WINDOW = 0x08000000
u.SetForegroundWindow.argtypes = [W.HWND]; u.GetParent.argtypes = [W.HWND]; u.GetParent.restype = W.HWND; u.GetForegroundWindow.restype = W.HWND
u.SetProcessDpiAwarenessContext.argtypes = [C.c_void_p]; u.SetProcessDpiAwarenessContext(C.c_void_p(-4))
CB = C.WINFUNCTYPE(W.BOOL, W.HWND, W.LPARAM)

def klasa(h): b = C.create_unicode_buffer(80); u.GetClassNameW(W.HWND(h), b, 80); return b.value
def pid_okna(h): p = W.DWORD(); u.GetWindowThreadProcessId(W.HWND(h), C.byref(p)); return p.value
def tekst(h): b = C.create_unicode_buffer(600); u.SendMessageTimeoutW(W.HWND(h), 0xD, C.c_size_t(600), b, 2, 2000, None); return b.value
def okno(pid):
    r = []
    def f(h, _):
        if u.IsWindowVisible(W.HWND(h)) and pid_okna(h) == pid and klasa(h) == '#32770': r.append(h)
        return True
    u.EnumWindows(CB(f), 0); return r[0] if r else None
def dzieci(h):
    r = []
    def f(x, _): r.append((x, klasa(x), u.GetDlgCtrlID(W.HWND(x)), klasa(u.GetParent(W.HWND(x)) or 0))); return True
    u.EnumChildWindows(W.HWND(h), CB(f), 0); return r

def pokaz(folder):
    """osobny proces: jedno okno Zapisz, stojace w folderze"""
    o = C.WinDLL('ole32'); s = C.WinDLL('shell32')
    class G(C.Structure): _fields_ = [('b', C.c_ubyte * 16)]
    def g(t): r = G(); o.CLSIDFromString(C.c_wchar_p('{' + t + '}'), C.byref(r)); return r
    def m(p, i, *a, t=()): return C.WINFUNCTYPE(C.c_long, C.c_void_p, *t)(C.cast(C.cast(p, C.POINTER(C.c_void_p))[0], C.POINTER(C.c_void_p))[i])(p, *a)
    o.CoInitializeEx(None, 2); d = C.c_void_p(); it = C.c_void_p(); op = W.DWORD()
    o.CoCreateInstance(C.byref(g('C0B4E2F3-BA21-4773-8DBA-335EC946EB8B')), None, 1, C.byref(g('84BCCD23-5FDE-4CDB-AEA4-AF64B83D78AB')), C.byref(d))
    m(d, 10, C.byref(op), t=(C.c_void_p,)); m(d, 9, (op.value | 0x40 | 8 | 0x2000000) & ~2, t=(W.DWORD,))      # FORCEFILESYSTEM, NOCHANGEDIR, DONTADDTORECENT, bez pytania o nadpisanie
    s.SHCreateItemFromParsingName(C.c_wchar_p(folder), None, C.byref(g('43826D1E-E718-42EE-BC55-A1E261C37BFE')), C.byref(it))
    m(d, 12, it, t=(C.c_void_p,)); m(d, 17, 'Save As (practice)', t=(C.c_wchar_p,)); m(d, 15, 'my note.txt', t=(C.c_wchar_p,)); m(d, 3, None, t=(W.HWND,))

def main():
    exe = os.path.abspath(sys.argv[1]); ile = int(sys.argv[2]) if len(sys.argv) > 2 else 10; zdjecie = sys.argv[3] if len(sys.argv) > 3 and sys.argv[3] != '-' else None; lit = sys.argv[4].rstrip(':') + ':' if len(sys.argv) > 4 else None
    root = tempfile.mkdtemp(prefix='rf-okna-'); f = {n: os.path.join(root, n) for n in ('Ordinary', 'Empty', 'Target')}
    for p in f.values(): os.mkdir(p)
    for n in ('Ordinary', 'Target'): open(os.path.join(f[n], 'a file.txt'), 'w').write('x')
    if lit:
        assert not os.path.exists(lit + '\\'), lit + ' jest zajete'
        os.mkdir(os.path.join(root, 'Root')); subprocess.run(['subst', lit, os.path.join(root, 'Root')], check=True); f['Root'] = lit + '\\'
    env = dict(os.environ, RUSTYFILES_CONFIG_DIR=os.path.join(root, 'config')); os.mkdir(env['RUSTYFILES_CONFIG_DIR'])
    print('Windows', sys.getwindowsversion()[:3], 'program', exe, flush=True); suma = {}
    for i in range(ile):
        for skad in [n for n in ('Ordinary', 'Empty', 'Root') if n in f]:
            p = subprocess.Popen([sys.executable, os.path.abspath(__file__), '--okno', f[skad]], creationflags=NO_WINDOW); h = None; t = time.time()
            # (venv i skrot ze sklepu daja osobny proces: okno moze nalezec do dziecka; wtedy podaj prawdziwy python.exe)
            while not h and time.time() - t < 20 and p.poll() is None: time.sleep(.05); h = okno(p.pid)
            if not h: print(skad, 'okno sie nie pokazalo'); p.poll() is None and p.kill(); continue
            try:
                u.SetForegroundWindow(W.HWND(h)); time.sleep(1.5); d = dzieci(h); caly = any(x[1] == 'msctls_progress32' for x in d); pole = any(x[1] == 'Edit' and x[2] == 41477 for x in d)
                pn = next((x[0] for x in d if x[1] == 'Edit' and x[2] == 1001), None); pn and u.PostMessageW(W.HWND(pn), 0x102, ord('z'), 0); time.sleep(.3); przed = pn and tekst(pn)
                przod = u.GetForegroundWindow() == h
                if zdjecie and i == 0 and skad == 'Ordinary':
                    subprocess.run(['powershell', '-NoProfile', '-Command', "Add-Type -A System.Windows.Forms,System.Drawing; $r=[Windows.Forms.Screen]::PrimaryScreen.Bounds; $b=New-Object Drawing.Bitmap $r.Width,$r.Height; [Drawing.Graphics]::FromImage($b).CopyFromScreen(0,0,0,0,$b.Size); $b.Save($env:PLIK)"], env=dict(os.environ, PLIK=os.path.abspath(zdjecie)), creationflags=NO_WINDOW)
                t = time.time(); kod = subprocess.run([exe, '--dialog-jump', str(h), f['Target']], env=env, creationflags=NO_WINDOW, timeout=30).returncode; ms = round((time.time() - t) * 1000)
                pasek = next((tekst(x[0]) for x in dzieci(h) if x[1] == 'ToolbarWindow32' and x[3] == 'Breadcrumb Parent'), '?'); jest = pasek.rstrip('\\').endswith('Target'); nazwa = next((tekst(x[0]) for x in dzieci(h) if x[1] == 'Edit' and x[2] == 1001), '?')
                print(f'{i + 1:2} {skad:8} pasek caly={caly!s:5} pole={pole!s:5} z przodu={przod!s:5} kod={kod} w folderze={jest!s:5} nazwa {przed!r} -> {nazwa!r} {ms} ms', flush=True)
                suma.setdefault(skad, collections.Counter())[(f'pasek caly={caly}', f'kod {kod}', f'w folderze={jest}', f'nazwa ta sama={nazwa == przed}')] += 1
            finally:
                u.PostMessageW(W.HWND(h), 0x10, 0, 0)
                try: p.wait(5)
                except subprocess.TimeoutExpired: p.kill()      # (wlasny proces, uchwyt od nas)
    if lit: subprocess.run(['subst', lit, '/D'])
    for s, c in suma.items():
        print('==', s)
        for a, n in c.most_common(): print('  ', n, 'x', ', '.join(a))
if __name__ == '__main__': pokaz(sys.argv[2]) if sys.argv[1] == '--okno' else main()
