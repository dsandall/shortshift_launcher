#!/usr/bin/env python3
"""Turn pinned images into release tarballs and pin them in modules/images.toml.

    scripts/image_tarballs.py --out DIR [--write] [--dind] KEY...

For each pin KEY (base first when it is named), from the image its `ref` names in the
local docker:

  1. `docker save` it. The tarball must come from a graphdriver ("classic") image store,
     which saves uncompressed layers: a containerd-store save keeps the registry's gzip
     layers, which zstd cannot shrink (base: 244 MB that way, 156 MB from a classic save).
     `--dind` routes the save through a throwaway classic-store docker:29-dind (needed on
     Docker 29 / Docker Desktop hosts); GitHub's runners are classic already.
  2. Drop the layers it shares with [base] when its layer chain starts with base's
     (`layers_from = "base"`): the launcher loads base first, and docker load skips the
     layers it already has.
  3. zstd -19 it to `<repo>-<tag>-<arch>-<sha12>.tar.zst` in DIR. The name carries the
     content's sha, so release assets are only ever added, never replaced.
  4. Print (with --write, also store) `[KEY.tarball.<arch>]`: file, size, sha256, image_id (the
     config digest, what a graphdriver daemon reports), manifest (the archive's manifest
     digest, what a containerd-store daemon reports) and layers_from.

Upload DIR's files to the `images` release. Needs docker,
zstd and python3 (no third-party modules).
"""

import argparse
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile
import tomllib

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
PINS = os.path.join(ROOT, "modules", "images.toml")
DIND = "ss-image-tarballs-dind"


def sh(*args, **kw):
    return subprocess.run(args, check=True, text=True, capture_output=True, **kw).stdout.strip()


def sha256(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for b in iter(lambda: f.read(1 << 20), b""):
            h.update(b)
    return h.hexdigest()


class Docker:
    """The daemon saves come from: the host's, or a classic-store dind (--dind)."""

    def __init__(self, dind, mem):
        self.dind = dind
        self.mem = mem
        self.started = False

    def store(self):
        return sh("docker", "info", "--format", "{{json .DriverStatus}}")

    def arch(self):
        return sh("docker", "version", "--format", "{{.Server.Arch}}")

    def start(self, workdir):
        if not self.dind or self.started:
            return
        cfg = os.path.join(workdir, "daemon.json")
        with open(cfg, "w") as f:
            json.dump({"features": {"containerd-snapshotter": False}}, f)
        subprocess.run(["docker", "rm", "-f", DIND], capture_output=True)
        sh("docker", "run", "-d", "--privileged", "--name", DIND, "-m", self.mem,
           "-v", f"{cfg}:/etc/docker/daemon.json:ro", "-v", f"{workdir}:/work",
           "docker:29-dind", "dockerd", "--iptables=false", "--bridge=none")
        for _ in range(60):
            if subprocess.run(["docker", "exec", DIND, "docker", "info"], capture_output=True).returncode == 0:
                break
            subprocess.run(["sleep", "1"])
        else:
            sys.exit("the dind daemon did not start")
        st = sh("docker", "exec", DIND, "docker", "info", "--format", "{{.Driver}}")
        if "snapshotter" in sh("docker", "exec", DIND, "docker", "info", "--format", "{{json .DriverStatus}}"):
            sys.exit(f"the dind daemon still uses the containerd store ({st})")
        self.started = True

    def stop(self):
        if self.started:
            subprocess.run(["docker", "rm", "-fv", DIND], capture_output=True)

    def save(self, ref, out, workdir):
        if not self.dind:
            sh("docker", "save", "-o", out, ref)
            return
        self.start(workdir)
        save = subprocess.Popen(["docker", "save", ref], stdout=subprocess.PIPE)
        subprocess.run(["docker", "exec", "-i", DIND, "docker", "load", "-q"], stdin=save.stdout,
                       check=True, capture_output=True)
        if save.wait() != 0:
            sys.exit(f"docker save {ref} failed")
        name = os.path.basename(out)
        sh("docker", "exec", DIND, "docker", "save", "-o", f"/work/{name}", ref)
        sh("docker", "exec", DIND, "chmod", "644", f"/work/{name}")
        if os.path.abspath(out) != os.path.join(workdir, name):
            shutil.move(os.path.join(workdir, name), out)


def read_layout(path):
    """(config digest, manifest digest, layer paths, repo tags) of a docker-save archive."""
    with tarfile.open(path) as t:
        manifest = json.load(t.extractfile("manifest.json"))
        index = json.load(t.extractfile("index.json"))
    if len(manifest) != 1 or len(index.get("manifests", [])) != 1:
        sys.exit(f"{path}: expected exactly one image in the archive")
    m = manifest[0]
    config = "sha256:" + os.path.basename(m["Config"])
    return config, index["manifests"][0]["digest"], m["Layers"], m.get("RepoTags") or []


def strip_layers(src, drop, dst):
    """Copy archive src to dst without the member paths in drop."""
    n = 0
    with tarfile.open(src) as i, tarfile.open(dst, "w", format=tarfile.PAX_FORMAT) as o:
        for ti in i:
            if ti.name in drop:
                n += 1
                continue
            o.addfile(ti, i.extractfile(ti) if ti.isfile() else None)
    if n != len(drop):
        sys.exit(f"{src}: dropped {n} of {len(drop)} shared layers")


def file_stem(ref):
    repo, _, tag = ref.rpartition(":")
    return f"{repo.rsplit('/', 1)[-1]}-{tag}"


def entry(key, arch, file, sha, config, manifest, layers_from, size):
    lines = [f"[{key}.tarball.{arch}]", f'file = "{file}"', f'size = {size}', f'sha256 = "{sha}"',
             f'image_id = "{config}"', f'manifest = "{manifest}"']
    if layers_from:
        lines.append(f'layers_from = "{layers_from}"')
    return "\n".join(lines) + "\n"


def write_entry(text, key, arch, block):
    """images.toml with [key.tarball.arch] replaced by block (or added at the end of [key])."""
    lines = text.splitlines(keepends=True)
    header = re.compile(r"^\[([^\]]+)\]\s*$")
    own = f"{key}.tarball.{arch}"
    out, i = [], 0
    # drop the old block
    while i < len(lines):
        m = header.match(lines[i])
        if m and m.group(1) == own:
            i += 1
            while i < len(lines) and not header.match(lines[i]) and lines[i].strip():
                i += 1
            while i < len(lines) and not lines[i].strip():
                i += 1
            continue
        out.append(lines[i])
        i += 1
    lines = out
    # the end of [key] and its sub-tables: before the comment lines that lead the next table
    start = next((n for n, l in enumerate(lines) if (m := header.match(l)) and m.group(1) == key), None)
    if start is None:
        sys.exit(f"{PINS} has no [{key}]")
    end = len(lines)
    for n in range(start + 1, len(lines)):
        m = header.match(lines[n])
        if m and not m.group(1).startswith(key + "."):
            end = n
            while end > start and (lines[end - 1].lstrip().startswith("#") or not lines[end - 1].strip()):
                end -= 1
            break
    while end > start and not lines[end - 1].strip():
        end -= 1
    new = lines[:end] + ["\n", block] + (["\n"] if end < len(lines) and lines[end].strip() else []) + lines[end:]
    if end == len(lines) and not new[-1].endswith("\n"):
        new.append("\n")
    return "".join(new)


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("keys", nargs="+", help="pin keys in modules/images.toml")
    ap.add_argument("--out", required=True, help="directory for the tarballs")
    ap.add_argument("--write", action="store_true", help="store the entries in modules/images.toml")
    ap.add_argument("--dind", action="store_true", help="save through a classic-store dind")
    ap.add_argument("--dind-memory", default="8g")
    ap.add_argument("--level", default="19", help="zstd level (default 19)")
    a = ap.parse_args()

    with open(PINS, "rb") as f:
        pins = tomllib.load(f)
    for k in a.keys:
        if k not in pins:
            sys.exit(f"{PINS} has no [{k}]")
    keys = sorted(a.keys, key=lambda k: k != "base")
    os.makedirs(a.out, exist_ok=True)
    out = os.path.abspath(a.out)
    d = Docker(a.dind, a.dind_memory)
    if not a.dind and "snapshotter" in d.store():
        sys.exit("this daemon uses the containerd image store, whose saves keep gzip layers; "
                 "pass --dind")
    arch = d.arch()
    work = tempfile.mkdtemp(prefix="image-tarballs-", dir=out)
    os.chmod(work, 0o777)
    base_layers = None
    blocks = []
    try:
        base_ref = pins["base"]["ref"]
        for key in keys:
            ref = pins[key]["ref"]
            raw = os.path.join(work, f"{key}.tar")
            print(f"== [{key}] {ref}: docker save", flush=True)
            d.save(ref, raw, work)
            config, manifest, layers, tags = read_layout(raw)
            if tags != [ref]:
                sys.exit(f"{raw}: tagged {tags}, expected [{ref}]")
            if key == "base":
                base_layers = layers
            layers_from = None
            if key != "base":
                if base_layers is None:
                    braw = os.path.join(work, "base.tar")
                    d.save(base_ref, braw, work)
                    base_layers = read_layout(braw)[2]
                if layers[: len(base_layers)] == base_layers:
                    layers_from = "base"
                    stripped = raw + ".delta"
                    strip_layers(raw, set(base_layers), stripped)
                    os.replace(stripped, raw)
            zst = raw + ".zst"
            print(f"   zstd -{a.level} ({os.path.getsize(raw) >> 20} MiB in)", flush=True)
            subprocess.run(["zstd", "-q", f"-{a.level}", "-T0", "-f", raw, "-o", zst], check=True)
            os.remove(raw)
            sha = sha256(zst)
            file = f"{file_stem(ref)}-{arch}-{sha[:12]}.tar.zst"
            os.replace(zst, os.path.join(out, file))
            print(f"   {file} {os.path.getsize(os.path.join(out, file)) >> 20} MiB", flush=True)
            size = os.path.getsize(os.path.join(out, file))
            blocks.append((key, entry(key, arch, file, sha, config, manifest, layers_from, size)))
    finally:
        d.stop()
        shutil.rmtree(work, ignore_errors=True)

    print()
    for _, b in blocks:
        print(b)
    if a.write:
        text = open(PINS).read()
        for key, b in blocks:
            text = write_entry(text, key, arch, b)
        tomllib.loads(text)
        open(PINS, "w").write(text)
        print(f"wrote {len(blocks)} entries to {PINS}")


if __name__ == "__main__":
    main()
