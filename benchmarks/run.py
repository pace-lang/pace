#!/usr/bin/env python3
"""Build, SHA-256 verify, and benchmark all 12 programs across pace, zev, foundation, blood, zig, c, and rust."""
import argparse
import hashlib
import json
import os
import pathlib
import platform
import re
import shutil
import statistics
import subprocess
import sys
import time

ROOT = pathlib.Path(__file__).resolve().parent
REPO = ROOT.parent
OUT = ROOT / ".out"

LANGS = ("pace", "zev", "foundation", "blood", "zig", "c", "rust")


def fastest_core():
    def speed(core):
        try:
            return int(open(f"/sys/devices/system/cpu/cpu{core}/cpufreq/cpuinfo_max_freq").read())
        except (OSError, ValueError):
            return 0
    return max(sorted(os.sched_getaffinity(0), reverse=True), key=speed)


def find_pace():
    return shutil.which("pace")


def find_zev():
    local = REPO / "target" / "release" / "zev"
    if local.exists():
        return str(local)
    return shutil.which("zev")


def find_foundation():
    if shutil.which("foundationc"):
        return shutil.which("foundationc"), dict(os.environ)
    sdk_root = os.environ.get("FOUNDATION_SDK_ROOT")
    if sdk_root:
        cand = pathlib.Path(sdk_root) / "bin" / "foundationc"
        if cand.exists():
            env = dict(os.environ)
            env["PATH"] = str(cand.parent) + os.pathsep + env["PATH"]
            return str(cand), env
    return None, dict(os.environ)


def find_blood():
    if shutil.which("blood"):
        return shutil.which("blood"), dict(os.environ)
    sdk_root = os.environ.get("BLOOD_SDK_ROOT")
    if sdk_root:
        for cand in pathlib.Path(sdk_root).rglob("blood"):
            if cand.is_file() and os.access(cand, os.X_OK):
                env = dict(os.environ)
                env["PATH"] = str(cand.parent) + os.pathsep + env["PATH"]
                env.setdefault("BLOOD_CC", "clang")
                return str(cand), env
    return None, dict(os.environ)


def build_lang(lang, prog, out_dir, pace_bin, zev_bin, fn_bin, fn_env, blood_bin, blood_env):
    exe = out_dir / f"{lang}-{prog}"
    if lang == "pace":
        cmd = [pace_bin, "build", "--release", f"{prog}.pace"]
        return cmd, ROOT / "pace", dict(os.environ), ROOT / "pace" / "build" / prog
    if lang == "zev":
        src = ROOT / "zev" / f"{prog}.zev"
        cmd = [zev_bin, "build", "--release", str(src), "-o", str(exe)]
        return cmd, ROOT / "zev", dict(os.environ), exe
    if lang == "foundation":
        src = ROOT / "foundation" / f"{prog}.fn"
        cmd = [fn_bin, "build", f"{prog}.fn", "--backend", "forge", "-o", str(exe)]
        return cmd, ROOT / "foundation", fn_env, exe
    if lang == "blood":
        src = ROOT / "blood" / f"{prog}.blood"
        pkg = out_dir / "blood_pkg" / prog
        pkg.mkdir(parents=True, exist_ok=True)
        (pkg / "package.blood").write_text(
            'Package {\n    name: "bench"\n    version: "0.1.0"\n    entry: "bench.main"\n}\n'
        )
        (pkg / "main.blood").write_text("namespace bench\n\n" + src.read_text())
        env = dict(blood_env)
        env.setdefault("BLOOD_CPU", "generic")
        cmd = [blood_bin, "build", "--release", "-o", str(exe)]
        return cmd, pkg, env, exe
    if lang == "c":
        src = ROOT / "c" / f"{prog}.c"
        cmd = ["gcc", "-O3", str(src), "-o", str(exe)]
        return cmd, ROOT / "c", dict(os.environ), exe
    if lang == "rust":
        src = ROOT / "rust" / f"{prog}.rs"
        cmd = ["rustc", "--edition", "2021", "-C", "opt-level=3", str(src), "-o", str(exe)]
        return cmd, ROOT / "rust", dict(os.environ), exe
    if lang == "zig":
        src = ROOT / "zig" / f"{prog}.zig"
        cmd = ["zig", "build-exe", "-O", "ReleaseFast", str(src), f"-femit-bin={exe}"]
        return cmd, ROOT / "zig", dict(os.environ), exe
    raise ValueError(lang)


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--langs", default=",".join(LANGS), help="comma-separated languages")
    p.add_argument("--cases", default="", help="comma-separated case file stems (default: all)")
    p.add_argument("--rounds", type=int, default=5)
    p.add_argument("--core", type=int, default=None)
    p.add_argument("-o", "--output", type=pathlib.Path, default=None)
    args = p.parse_args()

    expected = json.loads((ROOT / "expected.json").read_text())
    progs = [s.strip() for s in args.cases.split(",") if s.strip()] or list(expected.keys())
    requested = [s.strip() for s in args.langs.split(",") if s.strip()]

    pace_bin = find_pace()
    zev_bin = find_zev()
    fn_bin, fn_env = find_foundation()
    blood_bin, blood_env = find_blood()
    avail = {
        "pace": pace_bin,
        "zev": zev_bin,
        "foundation": fn_bin,
        "blood": blood_bin,
        "zig": shutil.which("zig"),
        "c": shutil.which("gcc"),
        "rust": shutil.which("rustc"),
    }
    langs = [l for l in requested if avail.get(l)]
    skipped = [l for l in requested if not avail.get(l)]
    if skipped:
        print(f"Skipping unavailable compilers: {', '.join(skipped)}", file=sys.stderr)
    if not langs:
        sys.exit("No compilers available.")

    OUT.mkdir(parents=True, exist_ok=True)
    if hasattr(os, "sched_setaffinity"):
        core = fastest_core() if args.core is None else args.core
        os.sched_setaffinity(0, {core})
    else:
        core = None

    cpu = platform.processor()
    try:
        cpu = re.search(r"model name\s*:\s*(.+)", open("/proc/cpuinfo").read())[1]
    except (OSError, TypeError):
        pass
    print(f"CPU: {cpu} (pinned core {core}) | rounds: {args.rounds} (+1 warmup)\n")

    # Build all binaries
    built = {l: {} for l in langs}
    build_ms = {l: {} for l in langs}
    for lang in langs:
        for prog in progs:
            cmd, cwd, env, exe = build_lang(lang, prog, OUT, pace_bin, zev_bin, fn_bin, fn_env, blood_bin, blood_env)
            t0 = time.perf_counter_ns()
            r = subprocess.run(cmd, cwd=cwd, env=env, capture_output=True, text=True)
            build_ms[lang][prog] = round((time.perf_counter_ns() - t0) / 1e6, 1)
            if r.returncode != 0 or not exe.exists():
                sys.exit(f"BUILD FAIL {lang}/{prog}:\n{r.stderr or r.stdout}")
            built[lang][prog] = exe

    # Run and verify SHA-256
    results = {"cpu": cpu, "core": core, "rounds": args.rounds, "langs": langs, "cases": {}}
    hdr = f"{'Case':12s} | " + " | ".join(f"{l:>10s}" for l in langs)
    print(hdr)
    print("-" * len(hdr))
    totals = {l: 0.0 for l in langs}
    for prog in progs:
        name = expected[prog]["name"]
        exp_sha = expected[prog]["sha256"]
        row = {"sha256": exp_sha, "ms": {}, "median_ms": {}, "bytes": {}, "build_ms": {}}
        cols = []
        for lang in langs:
            exe = built[lang][prog]
            ms = []
            for turn in range(args.rounds + 1):
                t0 = time.perf_counter_ns()
                r = subprocess.run([str(exe)], capture_output=True, stdin=subprocess.DEVNULL)
                dt = (time.perf_counter_ns() - t0) / 1e6
                if r.returncode != 0:
                    sys.exit(f"RUN FAIL {lang}/{prog}: exit {r.returncode}\n{r.stderr.decode(errors='replace')}")
                got = hashlib.sha256(r.stdout.strip()).hexdigest()
                if got != exp_sha:
                    sys.exit(f"HASH MISMATCH {lang}/{prog}: got {got} expected {exp_sha} (stdout={r.stdout[:80]!r})")
                if turn > 0:
                    ms.append(round(dt, 3))
            med = statistics.median(ms)
            totals[lang] += med
            row["ms"][lang] = ms
            row["median_ms"][lang] = round(med, 3)
            row["bytes"][lang] = exe.stat().st_size
            row["build_ms"][lang] = build_ms[lang][prog]
            cols.append(f"{med:8.1f}ms")
        results["cases"][prog] = row
        print(f"{name:12s} | " + " | ".join(cols))

    print("-" * len(hdr))
    print(f"{'Total':12s} | " + " | ".join(f"{totals[l]:8.1f}ms" for l in langs))

    # Binary size summary
    print("\nBinary sizes (median):")
    for lang in langs:
        sizes = [results["cases"][p]["bytes"][lang] for p in progs]
        bm = [results["cases"][p]["build_ms"][lang] for p in progs]
        print(f"  {lang:10s}: {statistics.median(sizes)/1024:6.1f} KB  |  median build: {statistics.median(bm):6.1f} ms")

    if args.output:
        args.output.write_text(json.dumps(results, indent=2) + "\n")
        print(f"\nSaved JSON to {args.output}")


if __name__ == "__main__":
    main()
