# Pace v0.1.0 Benchmarks

*Tested on **AMD Ryzen 7 7730U with Radeon Graphics**, **15GiB RAM**, **Linux x86_64** (`pace_bench.py --warmups 2 --iterations 5 --clean`).*  
*Toolchains: `pace 0.1.0` (C11 `-O3`, `mimalloc`), `rustc 1.100.1`, `zig 0.17.1`, `go1.27.4`, `javac 27.0.1`, `Dart SDK 3.14.3`, `Python 3.15.3`.*

---

## Real-World Workloads (Observed)

### 1. Actor Fanout (`8 Workers x 12.5K Tasks = 100K Tasks`, 1,000 Batch Messages)
| Language | Median Time | p99 Time | Peak Memory | CPU Usage | Binary Size | Compile Time |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| Rust (`std::thread + mpsc`) | 2.729 ms | 3.500 ms | 17.86 MB | 248% | 4491.7 KB | 516.510 ms |
| Go (`goroutines + chan`) | 3.317 ms | 3.526 ms | 17.86 MB | 125% | 2300.2 KB | 82.107 ms |
| **Pace (`actor` pool)** | **3.948 ms** | **4.094 ms** | **17.86 MB** | **162%** | **144.1 KB** | **247.647 ms** |
| Dart (`Isolate.spawn` + ports) | 11.843 ms | 12.790 ms | 17.86 MB | 180% | 6557.7 KB | 2536.173 ms |
| Java (`VirtualThread`) | 73.470 ms | 78.622 ms | 42.35 MB | 207% | N/A | 1016.908 ms |

### 2. CLI Log Grep (`2.3MB / 30K Structured Lines`)
| Language | Median Time | p99 Time | Peak Memory | CPU Usage | Binary Size | Compile Time |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| Rust | 5.016 ms | 5.712 ms | 17.86 MB | 96% | 4418.5 KB | 222.846 ms |
| **Pace** | **6.604 ms** | **8.274 ms** | **17.86 MB** | **95%** | **150.8 KB** | **86.311 ms** |
| Go | 8.402 ms | 8.667 ms | 17.86 MB | 122% | 2451.5 KB | 53.460 ms |
| Dart AOT | 23.062 ms | 24.477 ms | 17.86 MB | 104% | 6450.5 KB | 1492.235 ms |
| Python 3.15 | 27.110 ms | 28.618 ms | 17.86 MB | 99% | N/A | N/A |

### 3. JSON 1MB Pipeline (`microsoftedge/Demos/json-dummy-data/1MB.json`, 3,168 records)
| Language | Median Time | p99 Time | Peak Memory | CPU Usage | Binary Size | Compile Time |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| **Pace (`std.json`)** | **16.109 ms** | **16.478 ms** | **17.86 MB** | **98%** | **267.9 KB** | **1953.061 ms** |
| Go (`encoding/json`) | 21.602 ms | 22.530 ms | 17.86 MB | 124% | 3834.4 KB | 74.353 ms |
| Dart AOT (`dart:convert`) | 29.642 ms | 30.032 ms | 17.86 MB | 102% | 6476.3 KB | 2376.118 ms |
| Python 3.15 (`json`) | 51.978 ms | 52.962 ms | 17.86 MB | 99% | N/A | N/A |

### 4. Object Churn Cache (`200K Ops / 2048 Cap`, ARC vs Tracing GC)
| Language | Median Time | p99 Time | Peak Memory | CPU Usage | Binary Size | Compile Time |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| Dart AOT | 51.259 ms | 53.606 ms | 17.86 MB | 100% | 6410.1 KB | 2044.053 ms |
| Go | 52.850 ms | 54.797 ms | 17.86 MB | 110% | 2320.2 KB | 82.702 ms |
| Rust | 52.879 ms | 56.228 ms | 17.86 MB | 99% | 4416.5 KB | 455.134 ms |
| **Pace (ARC)** | **111.540 ms** | **111.755 ms** | **17.86 MB** | **100%** | **146.6 KB** | **111.815 ms** |
| Java | 151.376 ms | 165.726 ms | 60.30 MB | 247% | N/A | 683.758 ms |
| Python 3.15 | 152.914 ms | 157.965 ms | 17.86 MB | 100% | N/A | N/A |

### 5. SQLite C FFI (`10K Inserts + Indexed Query`)
| Language | Median Time | p99 Time | Peak Memory | CPU Usage | Binary Size | Compile Time |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| **Pace (`@link sqlite3`)** | **7.220 ms** | **7.477 ms** | **17.98 MB** | **98%** | **146.8 KB** | **68.477 ms** |
| Dart AOT (`dart:ffi`) | 13.631 ms | 14.535 ms | 17.98 MB | 100% | 6428.7 KB | 1371.872 ms |
| Python 3.15 (`sqlite3`) | 34.661 ms | 35.171 ms | 17.98 MB | 99% | N/A | N/A |

### 6. HTTP JSON Server (`400 Requests / 16 Concurrency`, Python `urllib` Harness)
| Language | Median Time | p99 Time | Peak Memory | CPU Usage | Compile Time |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **Pace (`std.http`)** | **205.093 ms** | **286.496 ms** | **26.76 MB** | **168%** | **1831.412 ms** |
| Dart AOT | 386.398 ms | 388.874 ms | 26.75 MB | 194% | 2970.393 ms |
| Go | 387.204 ms | 389.150 ms | 26.86 MB | 197% | 103.624 ms |

---

## Baseline Microbenchmarks (Reference Only)

- **Startup Time:** Zig `0.759 ms`, Rust `1.176 ms`, **Pace `1.193 ms`**, Go `2.378 ms`, Dart `4.860 ms`, Python `23.059 ms`, Java `34.689 ms`.
- **Maps (`N=10K`, inlined seed + splitmix64 in Pace vs SipHash in Rust):** Zig `1.243 ms`, Rust `2.321 ms`, Go `2.890 ms`, **Pace `3.958 ms`**, Dart `4.722 ms`, Python `14.752 ms`, Java `25.233 ms`.
- **String Concat (`N=10K`):** Zig `0.569 ms`, Rust `1.793 ms`, **Pace `2.488 ms`**, Go `3.368 ms`, Dart `3.373 ms`, Python `13.584 ms`, Java `20.530 ms`.
- **Classes (`N=1M`, with `black_box` in Rust to prevent constant-folding):** Zig `1.933 ms`, **Pace `1.938 ms`**, Go `2.120 ms`, Rust `3.211 ms`, Dart `3.375 ms`, Java `28.656 ms`, Python `149.929 ms`.
- **Fibonacci (`N=35`):** **Pace `17.075 ms`**, Zig `21.624 ms`, Rust `27.163 ms`, Go `42.352 ms`, Java `51.300 ms`, Dart `62.386 ms`, Python `857.106 ms`.
