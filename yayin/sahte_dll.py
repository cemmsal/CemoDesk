"""Exe'nin yanina konmus sahte sistem dosyalari calisiyor mu? Kullanim: python -I sahte_dll.py <exe>
Her ad ayri denenir: sahte dosya kopyalanir, exe `--dene` ile acilir (hicbir seye dokunmadan 42 ile cikar).
Exe acilamazsa ya da sahte dosya calisirsa koruma eksiktir; ad build.rs'teki SYSTEM listesine eklenir."""
import ctypes, os, re, shutil, struct, subprocess, sys, tempfile, winreg
from concurrent.futures import ThreadPoolExecutor

SYS = os.path.join(os.environ["SystemRoot"], "System32")
CODE = r'''#include <windows.h>
BOOL WINAPI DllMain(HINSTANCE h, DWORD r, LPVOID p) { if (r == 1) { char a[600]; GetModuleFileNameA(h, a, 500); lstrcatA(a, ".calisti"); CloseHandle(CreateFileA(a, GENERIC_WRITE, 0, 0, CREATE_ALWAYS, 0, 0)); } return TRUE; }
'''

def imports(path):
    """Dosyanin acilista istedigi dosyalar."""
    try:
        d = open(path, "rb").read()
        o = struct.unpack_from("<I", d, 60)[0]
        n, opt = struct.unpack_from("<H", d, o + 6)[0], struct.unpack_from("<H", d, o + 20)[0]
        h = o + 24
        if struct.unpack_from("<H", d, h)[0] != 0x20B:
            return []
        sec = [struct.unpack_from("<IIII", d, h + opt + i * 40 + 8) for i in range(n)]
        off = lambda r: next(r - v + a for s, v, z, a in sec if v <= r < v + max(s, z))
        rva, out = struct.unpack_from("<I", d, h + 120)[0], []
        if not rva:
            return []
        i = off(rva)
        while True:
            name = struct.unpack_from("<5I", d, i)[3]
            if not name:
                return out
            q = off(name)
            out.append(d[q:d.index(b"\0", q)].decode().lower())
            i += 20
    except (OSError, StopIteration, struct.error, ValueError):
        return []

def main(exe):
    ctypes.windll.kernel32.SetErrorMode(0x8003)  # yukleme hatasi pencere acmasin
    known = {"ntdll.dll"}
    with winreg.OpenKey(winreg.HKEY_LOCAL_MACHINE, r"SYSTEM\CurrentControlSet\Control\Session Manager\KnownDLLs") as k:
        for i in range(winreg.QueryInfoKey(k)[1]):
            known.add(str(winreg.EnumValue(k, i)[1]).lower())
    todo, seen = imports(exe), set()
    while todo:
        n = todo.pop()
        if n not in seen and not n.startswith(("api-ms-", "ext-ms-")):
            seen.add(n)
            todo += imports(os.path.join(SYS, n))
    listed = {m.decode() for m in re.findall(rb'<file name="([a-z0-9_.-]+)" loadFrom', open(exe, "rb").read())}
    names = sorted((seen | listed) - known)
    root = tempfile.mkdtemp(prefix="sahte-dll-")
    try:
        os.makedirs(root + r"\k")
        open(root + r"\k\s.c", "w").write(CODE)
        subprocess.run(["gcc", "-shared", "-O1", "-s", "-o", root + r"\k\s.dll", root + r"\k\s.c"], check=True)
        shutil.copy(exe, root + r"\k\a.exe")
        def one(n):
            d = os.path.join(root, n or "yalin")
            os.makedirs(d)
            os.link(root + r"\k\a.exe", d + r"\CemoDesk.exe")
            if n:
                os.link(root + r"\k\s.dll", os.path.join(d, n))
            try:
                c = subprocess.run([d + r"\CemoDesk.exe", "--dene"], timeout=60).returncode
            except subprocess.TimeoutExpired:
                c = "zaman asimi"
            return n, c, any(f.endswith(".calisti") for f in os.listdir(d))
        if one("")[1] != 42:
            sys.exit("HATA: exe acilamadi")
        with ThreadPoolExecutor(5) as p:
            bad = [r for r in p.map(one, names) if r[1] != 42 or r[2]]
    finally:
        shutil.rmtree(root, ignore_errors=True)
    for n, c, ran in bad:
        print(f"HATA: {n} program klasorunden secildi ({c}{', calisti' if ran else ''})")
    print(f"{len(names)} sahte sistem dosyasi denendi, {len(bad)} tanesi secildi")
    if len(listed) < 50:
        sys.exit("HATA: manifestte sistem dosyasi listesi yok")
    sys.exit(bool(bad))

main(os.path.abspath(sys.argv[1]))
