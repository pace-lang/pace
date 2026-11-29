# Pace Language Benchmarking Report

> **Multi-language performance comparison across system, allocation, collection, string, and concurrency workloads.**  
> Generated using the automated Pace benchmarking harness ([`pace_bench.py`](file:///home/aniket/Documents/Projects/pace-team/pace/benchmarks/pace_bench.py)).

---

## 1. System & Toolchain Environment

- **Host Machine**: AMD Ryzen 7 7730U with Radeon Graphics (8 Cores, 16 Threads)
- **Memory**: 15 GiB RAM
- **Operating System**: Linux x86_64
- **Methodology**: 3 warmup runs + 10 measured runs per benchmark target; medians reported via `os.wait4` (`ru_maxrss`, CPU utilization) and wall-clock compile latency.

### Tested Compiler & Runtime Versions

| Tool | Version |
| :--- | :--- |
| **Pace** | `v0.6.0` (C Backend via GCC `-O3`, mimalloc allocator) |
| **Rust** | `rustc 1.100.0` (LLVM, `-O`) |
| **Zig** | `zig 0.17.1` (`-O ReleaseFast`) |
| **Go** | `go1.27.4` (`linux/amd64`) |
| **Java** | `javac 27.0.1` |
| **Dart** | `Dart SDK 3.14.0` (Native AOT exe) |
| **Python** | `Python 3.15.2` (CPython) |

---

## 2. Benchmark Results

### 1. Startup Time
*Measures process startup, runtime initialization (including lazy actor pool initialization), and clean exit.*

| Language | Execution Time (Median) | Peak Memory (RSS) | CPU Usage | Compile Latency |
| :--- | :--- | :--- | :--- | :--- |
| **Zig** | **0.533 ms** | 15.63 MB | 81% | 221.095 ms |
| **Pace** | **0.964 ms** | 15.63 MB | 90% | 122.905 ms |
| **Rust** | **1.003 ms** | 15.63 MB | 88% | 74.868 ms |
| **Go** | **1.770 ms** | 15.63 MB | 107% | 43.825 ms |
| **Dart** | **3.765 ms** | 15.63 MB | 98% | 1857.073 ms |
| **Python** | **23.177 ms** | 15.63 MB | 98% | N/A |
| **Java** | **25.590 ms** | 37.39 MB | 159% | 636.400 ms |

---

### 2. Object Allocation & Classes ($N = 1,000,000$ Instances)
*Evaluates small object construction, method dispatch, MIR Escape Analysis / `@inline` / direct heap placement, and ARC elision.*

| Language | Execution Time (Median) | Peak Memory (RSS) | CPU Usage | Compile Latency |
| :--- | :--- | :--- | :--- | :--- |
| **Rust** | **0.899 ms** | 15.57 MB | 89% | 85.335 ms |
| **Pace** | **0.963 ms** | 15.51 MB | 90% | 121.553 ms |
| **Go** | **2.654 ms** | 15.63 MB | 106% | 246.907 ms |
| **Dart** | **3.197 ms** | 15.63 MB | 99% | 1790.549 ms |
| **Java** | **32.541 ms** | 42.66 MB | 156% | 642.012 ms |
| **Python** | **191.230 ms** | 15.63 MB | 100% | N/A |

> **Key Finding**: Thanks to MIR Escape Analysis, `CopyPropagator`, `TreeShaker`, and in-place heap initialization, Pace executes 1M class operations in **0.963 ms / 15.51 MB** (down from 25.896 ms / 65.91 MB in v0.4.0 — **26.9x faster**), matching Rust and outperforming Go (**2.8x**) and Dart (**3.3x**).

---

### 3. Recursive Fibonacci ($\text{fib}(35)$)
*Stress tests recursive call overhead, stack frames, and leaf returns.*

| Language | Execution Time (Median) | Peak Memory (RSS) | CPU Usage | Compile Latency |
| :--- | :--- | :--- | :--- | :--- |
| **Pace** | **17.905 ms** | 15.63 MB | 99% | 130.213 ms |
| **Zig** | **26.081 ms** | 15.63 MB | 99% | 16125.002 ms |
| **Rust** | **28.522 ms** | 15.63 MB | 99% | 86.975 ms |
| **Go** | **51.377 ms** | 15.63 MB | 101% | 51.802 ms |
| **Java** | **60.952 ms** | 37.87 MB | 124% | 561.264 ms |
| **Dart** | **73.716 ms** | 15.63 MB | 100% | 1626.299 ms |
| **Python** | **1097.631 ms** | 15.63 MB | 100% | N/A |

> **Key Finding**: Pace leads all 7 languages on recursive `fib(35)` at **17.905 ms** (**1.6x faster** than Rust, **2.9x faster** than Go, **4.1x faster** than Dart).

---

### 4. Tight Loops ($N = 10,000,000$ Iterations)
*Measures integer loop arithmetic, register allocation, and native branch prediction.*

| Language | Execution Time (Median) | Peak Memory (RSS) | CPU Usage | Compile Latency |
| :--- | :--- | :--- | :--- | :--- |
| **Zig** | **0.569 ms** | 15.63 MB | 86% | 16251.331 ms |
| **Pace** | **0.887 ms** | 15.63 MB | 90% | 96.261 ms |
| **Rust** | **1.077 ms** | 15.63 MB | 90% | 67.993 ms |
| **Go** | **4.222 ms** | 15.63 MB | 106% | 50.911 ms |
| **Dart** | **6.545 ms** | 15.63 MB | 99% | 1639.648 ms |
| **Java** | **28.000 ms** | 38.00 MB | 154% | 601.682 ms |
| **Python** | **464.780 ms** | 15.63 MB | 100% | N/A |

---

### 5. Maps ($N = 10,000$ Operations)
*Evaluates native open-addressing linear-probing hash table insertions and lookups (`SplitMix64` / `FNV-1a`).*

| Language | Execution Time (Median) | Peak Memory (RSS) | CPU Usage | Compile Latency |
| :--- | :--- | :--- | :--- | :--- |
| **Zig** | **1.426 ms** | 15.63 MB | 94% | 16589.259 ms |
| **Rust** | **1.615 ms** | 15.63 MB | 94% | 217.397 ms |
| **Pace** | **2.840 ms** | 15.63 MB | 95% | 107.537 ms |
| **Go** | **4.334 ms** | 15.63 MB | 106% | 54.881 ms |
| **Dart** | **4.997 ms** | 15.63 MB | 98% | 1763.295 ms |
| **Python** | **19.297 ms** | 15.63 MB | 98% | N/A |
| **Java** | **32.498 ms** | 39.91 MB | 182% | 650.630 ms |

---

### 6. String Concatenation ($N = 10,000$ Appends via `StringBuilder`)
*Evaluates contiguous buffer growth, appends, and UTF-8 memory efficiency.*

| Language | Execution Time (Median) | Peak Memory (RSS) | CPU Usage | Compile Latency |
| :--- | :--- | :--- | :--- | :--- |
| **Rust** | **1.285 ms** | 15.63 MB | 90% | 177.197 ms |
| **Pace** | **2.362 ms** | 15.63 MB | 92% | 158.208 ms |
| **Go** | **2.986 ms** | 15.63 MB | 105% | 64.699 ms |
| **Dart** | **3.589 ms** | 15.63 MB | 98% | 1706.956 ms |
| **Python** | **17.210 ms** | 15.63 MB | 98% | N/A |
| **Java** | **24.749 ms** | 38.05 MB | 167% | 816.283 ms |

---

### 7. Actors & Message Passing ($N = 100,000$ Messages)
*Evaluates multi-threaded worker pools, detached `void` actor dispatch, and batch mailbox draining.*

| Language | Execution Time (Median) | Peak Memory (RSS) | CPU Usage | Compile Latency |
| :--- | :--- | :--- | :--- | :--- |
| **Pace** | **30.555 ms** | 17.65 MB | 152% | 135.636 ms |

> **Key Finding**: Batch-drained actor mailboxes, zero-alloc single-`self` actor dispatch, on-demand fiber `ucontext_t`, and detached `void` message passing reduced `Actors (N=100K)` from **112.555 ms / 111.60 MB** to **30.555 ms / 17.65 MB** (**3.7x faster**, **6.3x less memory**, ~3.27M messages/sec).
