"""Part naming and identity.json for a shortshift-oracle-data package (Dockerfile.oracle-data).

  --family PART   prjxray-db / RapidWright family dir (artix7, kintex7, spartan7, zynq7)
  --die PART      RapidWright die name (xc7k480tffg1156-2 -> xc7k480t)
  --write PART DIR  hash DIR/conn.db and DIR/rapidwright/<die>_db.dat into DIR/identity.json
"""
import hashlib
import json
import re
import sys
from pathlib import Path

FAMILIES = {'xc7a': 'artix7', 'xc7k': 'kintex7', 'xc7s': 'spartan7', 'xc7z': 'zynq7'}


def family(part):
    fam = FAMILIES.get(part[:4].lower())
    if not fam:
        sys.exit(f'{part}: not a 7-series part this oracle knows')
    return fam


def die(part):
    m = re.match(r'(xc7[aksz]\d+t?)', part.lower())
    if not m:
        sys.exit(f'{part}: cannot tell its die')
    return m.group(1)


def sha(path):
    h = hashlib.sha256()
    with open(path, 'rb') as f:
        for chunk in iter(lambda: f.read(1 << 20), b''):
            h.update(chunk)
    return h.hexdigest()


def write(part, out):
    out = Path(out)
    rw = f'rapidwright/{die(part)}_db.dat'
    ident = {
        'schema': 1,
        'part': part,
        'family': family(part),
        'die': die(part),
        'conn_db': 'conn.db',
        'conn_db_sha256': sha(out / 'conn.db'),
        'rapidwright_device': rw,
        'rapidwright_device_sha256': sha(out / rw),
    }
    (out / 'identity.json').write_text(json.dumps(ident, indent=1) + '\n')


if __name__ == '__main__':
    op, part = sys.argv[1], sys.argv[2]
    if op == '--family':
        print(family(part))
    elif op == '--die':
        print(die(part))
    elif op == '--write':
        write(part, sys.argv[3])
    else:
        sys.exit(f'unknown op {op}')
