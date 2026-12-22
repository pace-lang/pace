#!/usr/bin/env python3
import argparse
import os
import sys
import json
import time
import shutil
import subprocess
import statistics
import platform
from pathlib import Path

DEFAULT_WARMUPS = 3
DEFAULT_ITERATIONS = 10

def format_ms(ms):
    return f"{ms:.3f} ms"

def get_system_info():
    cpu = "Unknown CPU"
    try:
        with open('/proc/cpuinfo', 'r') as f:
            for line in f:
                if 'model name' in line:
                    cpu = line.split(':')[1].strip()
                    break
    except Exception:
        cpu = platform.processor()

    ram_gb = "Unknown"
    try:
        with open('/proc/meminfo', 'r') as f:
            for line in f:
                if 'MemTotal' in line:
                    ram_kb = int(line.split()[1])
                    ram_gb = round(ram_kb / (1024 * 1024))
                    break
    except Exception:
        pass

    os_name = f"{platform.system()} {platform.machine()}"
    return f"{cpu}, {ram_gb}GiB RAM, {os_name}"

def get_tool_versions():
    versions = {}
    cmds = {
        "rust": "rustc --version",
        "zig": "zig version",
        "go": "go version",
        "java": "javac --version",
        "dart": "dart --version",
        "python": "python3.15 --version",
        "pace": "../compiler/target/release/pace --version"
    }

    for lang, cmd in cmds.items():
        try:
            p = subprocess.run(cmd, shell=True, capture_output=True, text=True)
            out = p.stdout.strip() if p.stdout else p.stderr.strip()
            versions[lang] = out.split('\n')[0]
        except Exception:
            versions[lang] = "Unknown"

    return versions

def run_command(cmd, cwd, capture_output=False):
    import shlex
    cmd_args = shlex.split(cmd)
    t0 = time.perf_counter()
    if capture_output:
        p = subprocess.Popen(cmd_args, cwd=cwd, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
    else:
        p = subprocess.Popen(cmd_args, cwd=cwd, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, text=True)

    _, status, rusage = os.wait4(p.pid, 0)
    t1 = time.perf_counter()

    out = p.stdout.read() if (capture_output and p.stdout) else ""
    err = p.stderr.read() if p.stderr else ""
    returncode = os.waitstatus_to_exitcode(status) if hasattr(os, "waitstatus_to_exitcode") else os.WEXITSTATUS(status)

    ms = (t1 - t0) * 1000
    mem_kb = rusage.ru_maxrss

    cpu_time = rusage.ru_utime + rusage.ru_stime
    real_time = t1 - t0
    cpu_percent = (cpu_time / real_time) * 100 if real_time > 0 else 0

    return ms, mem_kb, cpu_percent, returncode, out, err

def get_color_code(ms, all_ms, is_pace):
    sorted_ms = sorted(all_ms)
    color = "#ca8a04"
    if len(sorted_ms) >= 2:
        if ms <= sorted_ms[1]:
            color = "#16a34a"
        elif ms >= sorted_ms[-2]:
            color = "#dc2626"

    val_str = f"{ms:.3f} ms"
    if is_pace:
        return f"$\\color{{{color}}}{{\\mathbf{{{val_str}}}}}$"
    return f"$\\color{{{color}}}{{\\text{{{val_str}}}}}$"

def verify_output(out, manifest, lang):
    expected_exact = manifest.get("expected_output")
    expected_contains = manifest.get("expected_contains")
    actual = out.strip()
    if expected_exact is not None and actual != expected_exact.strip():
        print(f"  FAILED output check for {lang}: expected {expected_exact!r}, got {actual!r}", flush=True)
        return False
    if expected_contains is not None and expected_contains not in actual:
        print(f"  FAILED output check for {lang}: expected substring {expected_contains!r}, got {actual!r}", flush=True)
        return False
    return True

def percentile(sorted_vals, q):
    if not sorted_vals:
        return 0.0
    if len(sorted_vals) == 1:
        return sorted_vals[0]
    pos = q * (len(sorted_vals) - 1)
    lo = int(pos)
    hi = min(lo + 1, len(sorted_vals) - 1)
    frac = pos - lo
    return sorted_vals[lo] + (sorted_vals[hi] - sorted_vals[lo]) * frac

def compute_exec_stats(exec_times, noise_cv_threshold=10.0):
    sorted_times = sorted(exec_times)
    median_ms = statistics.median(sorted_times)
    mean_ms = statistics.mean(sorted_times)
    stddev_ms = statistics.stdev(sorted_times) if len(sorted_times) >= 2 else 0.0
    min_ms = sorted_times[0]
    max_ms = sorted_times[-1]
    q1_ms = percentile(sorted_times, 0.25)
    q3_ms = percentile(sorted_times, 0.75)
    iqr_ms = q3_ms - q1_ms
    p99_ms = percentile(sorted_times, 0.99)
    cv_pct = (stddev_ms / mean_ms * 100.0) if mean_ms > 0 else 0.0
    noisy = len(sorted_times) >= 3 and cv_pct > noise_cv_threshold
    return {
        "exec_median": median_ms,
        "exec_mean": mean_ms,
        "exec_stddev": stddev_ms,
        "exec_min": min_ms,
        "exec_max": max_ms,
        "exec_q1": q1_ms,
        "exec_q3": q3_ms,
        "exec_iqr": iqr_ms,
        "exec_p99": p99_ms,
        "exec_cv_pct": cv_pct,
        "noisy": noisy,
        "exec_samples": [round(t, 4) for t in exec_times],
    }

def format_comparison_note(current, baseline, threshold_pct=5.0):
    base_med = baseline.get("exec_median")
    if not base_med or base_med <= 0:
        return None
    cur_med = current["exec_median"]
    delta_pct = (cur_med - base_med) / base_med * 100.0
    combined_iqr = max(current.get("exec_iqr", 0.0), baseline.get("exec_iqr", 0.0))
    within_noise = abs(cur_med - base_med) <= combined_iqr and abs(delta_pct) < threshold_pct * 2
    if within_noise:
        return f"~0 ({delta_pct:+.1f}%, within IQR)"
    if delta_pct > threshold_pct:
        return f"REGRESSION {delta_pct:+.1f}%"
    if delta_pct < -threshold_pct:
        return f"FASTER {delta_pct:+.1f}%"
    return f"{delta_pct:+.1f}%"

def main():
    parser = argparse.ArgumentParser(description="Pace Benchmarking Suite")
    parser.add_argument("--filter", help="Comma-separated benchmark directory or manifest names to run")
    parser.add_argument("--warmups", type=int, default=DEFAULT_WARMUPS, help="Number of warmup runs")
    parser.add_argument("--iterations", type=int, default=DEFAULT_ITERATIONS, help="Number of timed runs")
    parser.add_argument("--json", dest="json_out", help="Write structured results to JSON file")
    parser.add_argument("--compare", dest="compare_path", help="Compare results against a previous --json baseline")
    parser.add_argument("--noise-cv", type=float, default=10.0, help="Warn when CV%% exceeds this threshold (default: 10.0)")
    parser.add_argument("--regression-threshold", type=float, default=5.0, help="Flag regressions exceeding this %% delta (default: 5.0)")
    parser.add_argument("--clean", action="store_true", help="Remove build directories after running")
    args = parser.parse_args()

    baseline_results = None
    if args.compare_path:
        with open(args.compare_path, "r") as bf:
            baseline_data = json.load(bf)
            baseline_results = baseline_data.get("results", baseline_data)

    filters = [f.strip().lower() for f in args.filter.split(",") if f.strip()] if args.filter else None

    benchmarks_dir = Path("benchmarks")
    if not benchmarks_dir.exists():
        benchmarks_dir = Path(".")

    print("Pace Benchmarking Suite")
    print(f"Warmup runs: {args.warmups} | Measurement runs: {args.iterations}\n")

    sys_info = get_system_info()
    print(f"System: {sys_info}")

    versions = get_tool_versions()
    print("\nTool Versions:")
    for lang, ver in versions.items():
        print(f"  {lang.capitalize()}: {ver}")
    print()

    results = {}

    for d in sorted(benchmarks_dir.iterdir()):
        if not d.is_dir():
            continue

        manifest_path = d / "manifest.json"
        if not manifest_path.exists():
            continue

        with open(manifest_path, 'r') as f:
            manifest = json.load(f)

        name = manifest.get("name", d.name)
        if filters and d.name.lower() not in filters and name.lower() not in filters:
            continue

        targets = manifest.get("targets", {})
        results[name] = {}

        for lang, target in targets.items():
            build_cmd = target.get("build")
            run_cmd = target.get("run")

            build_dir = d / "build"
            build_dir.mkdir(exist_ok=True)

            compile_ms = None
            if build_cmd:
                print(f"Building {name} for {lang}", flush=True)
                t0 = time.perf_counter()
                p = subprocess.run(build_cmd, shell=True, cwd=d, capture_output=True, text=True)
                t1 = time.perf_counter()
                if p.returncode != 0:
                    print(f"  Build failed for {lang}: {p.stderr.strip()}", flush=True)
                    continue
                compile_ms = (t1 - t0) * 1000

            if (d / "bench").exists():
                shutil.copy(d / "bench", d / "build" / "bench")

            cmd_first = run_cmd.split()[0]
            bin_kb = None
            if cmd_first.startswith("./"):
                bin_path = d / cmd_first[2:]
                if not bin_path.exists():
                    print(f"  Skipping {lang}: {cmd_first} not found", flush=True)
                    continue
                bin_kb = bin_path.stat().st_size / 1024.0

            verified = True
            for w in range(max(1, args.warmups)):
                _, _, _, code, out, err = run_command(run_cmd, cwd=d, capture_output=(w == 0))
                if code != 0:
                    print(f"  Warmup failed for {lang} (exit {code}): {err.strip()}", flush=True)
                    verified = False
                    break
                if w == 0 and not verify_output(out, manifest, lang):
                    verified = False
                    break
            if not verified:
                continue

            exec_times = []
            rss_mems = []
            cpu_percents = []

            for _ in range(args.iterations):
                ms, mem, cpu, code, _, err = run_command(run_cmd, cwd=d)
                if code == 0:
                    exec_times.append(ms)
                    rss_mems.append(mem)
                    cpu_percents.append(cpu)
                else:
                    print(f"  Run failed for {lang} (exit {code}): {err.strip()}", flush=True)
                    break

            if not exec_times:
                continue

            stats = compute_exec_stats(exec_times, noise_cv_threshold=args.noise_cv)
            median_rss = statistics.median(rss_mems)
            median_cpu = statistics.median(cpu_percents)

            if stats["noisy"]:
                print(
                    f"  WARN noisy benchmark {name}/{lang}: CV={stats['exec_cv_pct']:.1f}% "
                    f"(IQR={stats['exec_iqr']:.3f} ms, min={stats['exec_min']:.3f} ms, max={stats['exec_max']:.3f} ms)",
                    flush=True,
                )

            results[name][lang] = {
                "compile_ms": compile_ms,
                "bin_kb": bin_kb,
                **stats,
                "mem_kb": median_rss,
                "cpu_percent": median_cpu
            }

        if args.clean and (d / "build").exists():
            shutil.rmtree(d / "build", ignore_errors=True)

    if args.json_out:
        with open(args.json_out, "w") as jf:
            json.dump({"system": sys_info, "versions": versions, "results": results}, jf, indent=2)

    print("\n" + "="*50)
    print("MARKDOWN OUTPUT FOR README.md")
    print("="*50 + "\n")

    parts = sys_info.split(',')
    if len(parts) >= 3:
        print(f"*Tested on **{parts[0]}**, **{parts[1].strip()}**, **{parts[2].strip()}**.*\n")

    for name, langs in results.items():
        if not langs:
            continue
        print(f"### {name.upper()}\n")
        if baseline_results is not None:
            print("| Language | Execution Time (Median) | Spread (IQR / σ / CV) | Range (min–max) | p99 Time | Peak Memory | CPU Usage | Binary Size | Compile Time | vs Baseline |")
            print("| :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- |")
        else:
            print("| Language | Execution Time (Median) | Spread (IQR / σ / CV) | Range (min–max) | p99 Time | Peak Memory | CPU Usage | Binary Size | Compile Time |")
            print("| :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- |")

        sorted_langs = sorted(langs.items(), key=lambda x: x[1]['exec_median'])
        all_ms = [x[1]['exec_median'] for x in sorted_langs]

        for lang, data in sorted_langs:
            lang_name = "**Pace**" if lang == "pace" else lang.capitalize()

            exec_str = get_color_code(data['exec_median'], all_ms, lang == "pace")
            noise_tag = " ⚠" if data.get("noisy") else ""
            spread_str = f"{data['exec_iqr']:.3f} / {data['exec_stddev']:.3f} ms ({data['exec_cv_pct']:.1f}%){noise_tag}"
            range_str = f"{data['exec_min']:.3f}–{data['exec_max']:.3f} ms"
            p99_str = f"{data['exec_p99']:.3f} ms"
            mem_str = f"{data['mem_kb'] / 1024:.2f} MB"
            cpu_str = f"{data['cpu_percent']:.0f}%"
            bin_str = f"{data['bin_kb']:.1f} KB" if data.get('bin_kb') is not None else "N/A"
            comp_str = f"{data['compile_ms']:.3f} ms" if data['compile_ms'] is not None else "N/A"

            if baseline_results is not None:
                base_entry = baseline_results.get(name, {}).get(lang)
                cmp_str = format_comparison_note(data, base_entry, args.regression_threshold) if base_entry else "N/A"
                print(f"| {lang_name} | {exec_str} | {spread_str} | {range_str} | {p99_str} | {mem_str} | {cpu_str} | {bin_str} | {comp_str} | {cmp_str} |")
            else:
                print(f"| {lang_name} | {exec_str} | {spread_str} | {range_str} | {p99_str} | {mem_str} | {cpu_str} | {bin_str} | {comp_str} |")
        print("\n")

if __name__ == "__main__":
    main()
