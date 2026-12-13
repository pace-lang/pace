# Pace v0.1.0 Benchmarks

*Tested on **AMD Ryzen 7 7730U with Radeon Graphics**, **15GiB RAM**, **Linux x86_64** (`pace_bench.py --warmups 2 --iterations 5`).*  
*Toolchains: `pace 0.1.0` (C11 `-O3`, `mimalloc`), `rustc 1.100.1`, `zig 0.17.1`, `go1.27.4`, `javac 27.0.1`, `Dart SDK 3.14.3`, `Python 3.15.2`.*

---

## Real-World Workloads (Observed)

### 1. Actor Fanout (`8 Workers x 12.5K Tasks = 100K Tasks`, 1,000 Batch Messages)
| Language | Median Time | p99 Time | Peak Memory | CPU Usage | Binary Size | Compile Time |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| Go (`goroutines + chan`) | 1.777 ms | 1.943 ms | 18.36 MB | 123% | 2300.2 KB | 458.989 ms |
| **Pace (`actor` pool)** | **2.506 ms** | **2.879 ms** | **18.36 MB** | **151%** | **188.2 KB** | **214.930 ms** |
| Rust (`std::thread + mpsc`) | 2.554 ms | 3.120 ms | 18.36 MB | 201% | 4491.7 KB | 358.409 ms |
| Dart (`Isolate.spawn` + ports) | 8.292 ms | 8.948 ms | 18.36 MB | 169% | 6557.7 KB | 1960.940 ms |
| Java (`VirtualThread`) | 53.183 ms | 58.154 ms | 42.64 MB | 202% | N/A | 750.583 ms |

### 2. CLI Log Grep (`2.3MB / 30K Structured Lines`)
| Language | Median Time | p99 Time | Peak Memory | CPU Usage | Binary Size | Compile Time |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| **Pace** | **4.739 ms** | **5.544 ms** | **17.90 MB** | **96%** | **194.9 KB** | **219.544 ms** |
| Rust | 4.905 ms | 5.598 ms | 17.90 MB | 96% | 4418.5 KB | 227.134 ms |
| Go | 6.426 ms | 7.981 ms | 17.90 MB | 113% | 2451.5 KB | 140.541 ms |
| Dart AOT | 21.930 ms | 23.377 ms | 17.90 MB | 104% | 6450.5 KB | 1803.638 ms |
| Python 3.15 | 26.683 ms | 28.661 ms | 17.90 MB | 99% | N/A | N/A |

### 3. JSON 1MB Pipeline (`microsoftedge/Demos/json-dummy-data/1MB.json`, 3,168 records)
| Language | Median Time | p99 Time | Peak Memory | CPU Usage | Binary Size | Compile Time |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| **Pace (`std.json`)** | **11.784 ms** | **12.899 ms** | **18.68 MB** | **98%** | **275.2 KB** | **1821.410 ms** |
| Go (`encoding/json`) | 11.972 ms | 12.644 ms | 18.68 MB | 119% | 3834.4 KB | 165.249 ms |
| Dart AOT (`dart:convert`) | 16.615 ms | 17.782 ms | 18.68 MB | 102% | 6476.3 KB | 1618.666 ms |
| Python 3.15 (`json`) | 32.938 ms | 33.852 ms | 18.68 MB | 99% | N/A | N/A |

### 4. Object Churn Cache (`200K Ops / 2048 Cap`, ARC vs Tracing GC)
| Language | Median Time | p99 Time | Peak Memory | CPU Usage | Binary Size | Compile Time |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| Go | 29.288 ms | 33.373 ms | 18.08 MB | 108% | 2320.2 KB | 156.567 ms |
| Rust | 30.965 ms | 31.706 ms | 18.08 MB | 99% | 4416.5 KB | 230.971 ms |
| Dart AOT | 41.277 ms | 43.078 ms | 18.08 MB | 100% | 6410.1 KB | 1638.414 ms |
| **Pace (ARC)** | **59.957 ms** | **60.535 ms** | **18.08 MB** | **100%** | **190.7 KB** | **224.372 ms** |
| Java | 90.622 ms | 91.989 ms | 60.23 MB | 243% | N/A | 471.934 ms |
| Python 3.15 | 101.675 ms | 102.524 ms | 18.08 MB | 100% | N/A | N/A |

### 5. SQLite C FFI (`10K Inserts + Indexed Query`)
| Language | Median Time | p99 Time | Peak Memory | CPU Usage | Binary Size | Compile Time |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| **Pace (`@link sqlite3`)** | **10.160 ms** | **11.061 ms** | **18.22 MB** | **98%** | **186.9 KB** | **204.143 ms** |
| Dart AOT (`dart:ffi`) | 12.407 ms | 13.349 ms | 18.22 MB | 100% | 6428.7 KB | 1625.354 ms |
| Python 3.15 (`sqlite3`) | 33.871 ms | 36.138 ms | 18.22 MB | 99% | N/A | N/A |

### 6. HTTP JSON Server (`400 Requests / 16 Concurrency`, Python `urllib` Harness)
- **Pace (`std.http`):** **173.503 ms** median (`181.697 ms` p99) — ahead of Dart (`179.091 ms`) and Go (`183.516 ms`), client-bound by Python `urllib` connection setup.

---

## Baseline Microbenchmarks (Reference Only)

- **Startup Time:** Zig `0.414 ms`, **Pace `0.893 ms`**, Rust `0.920 ms`, Go `1.438 ms`, Dart `2.793 ms`, Python `13.950 ms`, Java `19.477 ms`.
- **Maps (`N=10K`, inlined seed + splitmix64 in Pace vs SipHash in Rust):** Rust `1.490 ms`, **Pace `2.437 ms`**, Go `2.515 ms`, Dart `3.729 ms`, Python `16.909 ms`, Java `26.290 ms`.
- **String Concat (`N=10K`):** Rust `0.888 ms`, **Pace `1.410 ms`**, Go `1.646 ms`, Dart `2.844 ms`, Python `14.483 ms`, Java `22.253 ms`.
- **Classes (`N=1M`, with `black_box` in Rust to prevent constant-folding):** **Pace `0.922 ms`**, Rust `1.660 ms`, Go `2.294 ms`, Dart `3.294 ms`, Java `29.619 ms`, Python `176.022 ms`.
- **Fibonacci (`N=35`):** **Pace `15.766 ms`**, Rust `26.957 ms`, Go `52.572 ms`, Java `56.443 ms`, Dart `70.747 ms`, Python `1076.343 ms`.
