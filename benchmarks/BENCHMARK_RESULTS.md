# Pace v0.4.0-dev Benchmarks

*Tested on **AMD Ryzen 7 7730U with Radeon Graphics**, **15GiB RAM**, **Linux x86_64** (`pace_bench.py --warmups 2 --iterations 5 --clean`).*  
*Toolchains: `pace 0.4.0-dev` (C11 `-O3`, `mimalloc`), `rustc 1.100.1`, `zig 0.17.1`, `go1.27.4`, `javac 27.0.1`, `Dart SDK 3.14.3`, `Python 3.15.3`.*

---

## Real-World Workloads (Observed)

### 1. Actor Fanout (`8 Workers x 12.5K Tasks = 100K Tasks`, 1,000 Batch Messages)
| Language | Median Time | p99 Time | Peak Memory | CPU Usage | Binary Size | Compile Time |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| Go (`goroutines + chan`) | 1.573 ms | 1.631 ms | 17.88 MB | 122% | 2300.2 KB | 228.619 ms |
| **Pace (`actor` pool)** | **1.793 ms** | **2.120 ms** | **17.88 MB** | **158%** | **144.1 KB** | **198.073 ms** |
| Rust (`std::thread + mpsc`) | 1.840 ms | 2.080 ms | 17.88 MB | 303% | 4491.7 KB | 293.799 ms |
| Dart (`Isolate.spawn` + ports) | 5.981 ms | 7.040 ms | 17.88 MB | 177% | 6557.7 KB | 1713.536 ms |
| Java (`VirtualThread`) | 40.456 ms | 41.502 ms | 42.19 MB | 217% | N/A | 607.217 ms |

### 2. CLI Log Grep (`2.3MB / 30K Structured Lines`)
| Language | Median Time | p99 Time | Peak Memory | CPU Usage | Binary Size | Compile Time |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| **Pace** | **4.065 ms** | **4.446 ms** | **17.88 MB** | **97%** | **150.8 KB** | **177.154 ms** |
| Rust | 4.178 ms | 4.701 ms | 17.88 MB | 96% | 4418.5 KB | 223.432 ms |
| Go | 6.637 ms | 7.603 ms | 17.88 MB | 115% | 2451.5 KB | 43.954 ms |
| Dart AOT | 22.188 ms | 22.712 ms | 17.88 MB | 104% | 6450.5 KB | 1507.356 ms |
| Python 3.15 | 25.416 ms | 27.031 ms | 17.88 MB | 99% | N/A | N/A |

### 3. JSON 1MB Pipeline (`microsoftedge/Demos/json-dummy-data/1MB.json`, 3,168 records)
| Language | Median Time | p99 Time | Peak Memory | CPU Usage | Binary Size | Compile Time |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| Go (`encoding/json`) | 11.752 ms | 12.902 ms | 17.88 MB | 120% | 3834.4 KB | 46.613 ms |
| Dart AOT (`dart:convert`) | 16.656 ms | 17.635 ms | 17.88 MB | 102% | 6476.3 KB | 1596.696 ms |
| **Pace (`std.json`)** | **23.946 ms** | **26.681 ms** | **17.88 MB** | **99%** | **305.2 KB** | **1579.415 ms** |
| Python 3.15 (`json`) | 31.030 ms | 31.803 ms | 17.88 MB | 99% | N/A | N/A |

### 4. Object Churn Cache (`200K Ops / 2048 Cap`, ARC vs Tracing GC)
| Language | Median Time | p99 Time | Peak Memory | CPU Usage | Binary Size | Compile Time |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| Go | 28.936 ms | 33.648 ms | 18.01 MB | 109% | 2320.2 KB | 43.885 ms |
| Rust | 31.878 ms | 33.544 ms | 17.88 MB | 99% | 4416.5 KB | 232.676 ms |
| **Pace (ARC)** | **32.095 ms** | **32.270 ms** | **17.88 MB** | **99%** | **150.6 KB** | **183.428 ms** |
| Dart AOT | 42.718 ms | 44.484 ms | 18.01 MB | 100% | 6410.1 KB | 1535.813 ms |
| Java | 93.754 ms | 102.483 ms | 60.28 MB | 238% | N/A | 497.270 ms |
| Python 3.15 | 101.345 ms | 105.403 ms | 18.01 MB | 100% | N/A | N/A |

### 5. SQLite C FFI (`10K Inserts + Indexed Query`)
| Language | Median Time | p99 Time | Peak Memory | CPU Usage | Binary Size | Compile Time |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| **Pace (`@link sqlite3`)** | **5.993 ms** | **6.511 ms** | **17.54 MB** | **98%** | **146.8 KB** | **145.409 ms** |
| Dart AOT (`dart:ffi`) | 12.249 ms | 12.627 ms | 17.54 MB | 100% | 6428.7 KB | 1495.657 ms |
| Python 3.15 (`sqlite3`) | 31.860 ms | 32.917 ms | 17.54 MB | 99% | N/A | N/A |

### 6. HTTP JSON Server (`400 Requests / 16 Concurrency`, Python `urllib` Harness)
| Language | Median Time | p99 Time | Peak Memory | CPU Usage | Compile Time |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **Pace (`std.http`)** | **170.064 ms** | **175.500 ms** | **27.02 MB** | **150%** | **2198.678 ms** |
| Go | 172.464 ms | 178.258 ms | 27.08 MB | 172% | 131.590 ms |
| Dart AOT | 173.039 ms | 177.007 ms | 26.97 MB | 175% | 1943.519 ms |

---

## Baseline Microbenchmarks (Reference Only)

- **Startup Time:** Zig `0.442 ms`, Rust `0.816 ms`, Go `1.274 ms`, **Pace `1.369 ms`**, Dart `2.544 ms`, Python `13.463 ms`, Java `20.330 ms`.
- **Maps (`N=10K`, inlined seed + splitmix64 in Pace vs SipHash in Rust):** Zig `1.213 ms`, Rust `1.686 ms`, **Pace `2.260 ms`**, Go `2.680 ms`, Dart `3.865 ms`, Python `16.279 ms`, Java `24.418 ms`.
- **String Concat (`N=10K`):** Zig `0.677 ms`, Rust `0.875 ms`, **Pace `1.428 ms`**, Go `1.936 ms`, Dart `2.947 ms`, Python `14.501 ms`, Java `22.303 ms`.
- **Classes (`N=1M`, with `black_box` in Rust to prevent constant-folding):** **Pace `1.354 ms`**, Rust `1.444 ms`, Zig `1.810 ms`, Go `1.998 ms`, Dart `3.268 ms`, Java `28.932 ms`, Python `181.582 ms`.
- **Fibonacci (`N=35`):** **Pace `15.667 ms`**, Zig `23.797 ms`, Rust `24.974 ms`, Go `47.388 ms`, Java `56.417 ms`, Dart `63.966 ms`, Python `958.739 ms`.
