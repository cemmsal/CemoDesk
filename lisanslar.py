"""Exe'ye giren acik kaynak kutuphanelerin lisans metinlerini LISANSLAR.txt'de toplar."""
import json, os, re, subprocess
from pathlib import Path
cargo = Path.home() / '.cargo/bin/cargo.exe'
root = Path(__file__).parent
run = lambda *a: subprocess.run([str(cargo), *a], cwd=root, capture_output=True, text=True, encoding='utf-8', check=True).stdout
used = {tuple(l.split()[:2]) for l in run('tree', '--target', 'x86_64-pc-windows-gnu', '-e', 'normal', '--prefix', 'none').splitlines() if l.strip()}
pk = {(p['name'], 'v' + p['version']): p for p in json.loads(run('metadata', '--format-version', '1'))['packages']}
texts, missing = {}, []
for k in sorted(used):
    p = pk[k]
    if p['name'] == 'cemodesk': continue
    d = Path(p['manifest_path']).parent
    fs = [f for f in d.rglob('*') if f.is_file() and len(f.relative_to(d).parts) <= 4 and re.match(r'(licen[sc]e|copying|copyright|notice|ofl|ufl)', f.name, re.I) and f.suffix.lower() not in ('.rs', '.py', '.html')]
    if not fs: missing.append(f"{p['name']} {p['version']} ({p['license']}) {p['repository'] or ''}")
    for f in fs:
        t = f.read_text('utf-8', 'replace').strip()
        texts.setdefault(t, []).append(f"{p['name']} {p['version']} ({p['license']})")
out = ['CemoDesk asagidaki acik kaynak kutuphaneleri kullanir. Her birinin lisans metni altindadir.\n']
out += ['=' * 70 + '\n' + '\n'.join(sorted(set(n))) + '\n' + '-' * 70 + '\n' + t + '\n' for t, n in texts.items()]
if missing: out.append('=' * 70 + '\nPaketinde ayri lisans dosyasi olmayanlar:\n' + '\n'.join(missing) + '\n')
(root / 'LISANSLAR.txt').write_text('\n'.join(out), 'utf-8')
print(len(used) - 1, 'kutuphane,', len(texts), 'metin,', len(missing), 'dosyasiz')
lic = {}
for k in used: lic[pk[k]['license']] = lic.get(pk[k]['license'], 0) + 1
print({k: v for k, v in lic.items() if not k or not re.search('MIT|Apache|BSD|Zlib|ISC|Unlicense|CC0|0BSD', k)})
