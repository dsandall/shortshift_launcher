"""Print /opt/sta/identity.json: content hashes of what an STA reading or a sta-fidelity
verdict depends on, plus the source commits of the parts that are not hashed whole."""
import hashlib
import json
from pathlib import Path


def sha(path):
    h = hashlib.sha256()
    with open(path, 'rb') as f:
        for chunk in iter(lambda: f.read(1 << 20), b''):
            h.update(chunk)
    return h.hexdigest()


def tree_sha(root):
    """sha256 over (relative path, file sha) of every file under root, sorted."""
    root = Path(root).resolve()
    h = hashlib.sha256()
    for p in sorted(q for q in root.rglob('*') if q.is_file()):
        h.update(f'{p.relative_to(root)}\0{sha(p)}\n'.encode())
    return h.hexdigest()


print(json.dumps({
    'schema': 2,
    'rapidwright_jar_sha256': sha('/opt/sta/rapidwright.jar'),
    'conn_db_sha256': sha('/opt/sta/xc7a50t_conn.db'),
    'prjxray_commit': 'ae546d6b7648bf4df9cf63f0b25b2028b5623c43',
    'bitread_sha256': sha('/opt/sta/bin/bitread'),
    'prjxray_db_commit': '381966a746cb4cf4a7f854f0e53caa3bf74fbe62',
    'prjxray_db_artix7_sha256': tree_sha('/opt/sta/prjxray-db/artix7'),
}, indent=1))
