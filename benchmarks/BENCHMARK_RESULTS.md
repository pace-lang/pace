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
| Rust | 5.566 ms | 5.758 ms | 18.36 MB | 96% | 4418.5 KB | 279.413 ms |
| Go | 7.657 ms | 8.371 ms | 18.36 MB | 116% | 2451.5 KB | 195.352 ms |
| **Pace** | **18.288 ms** | **18.654 ms** | **18.36 MB** | **99%** | **194.9 KB** | **203.377 ms** |
| Dart AOT | 27.401 ms | 29.393 ms | 18.36 MB | 104% | 6450.5 KB | 1823.998 ms |
| Python 3.15 | 28.774 ms | 29.288 ms | 18.36 MB | 99% | N/A | N/A |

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
| Go | 30.674 ms | 31.919 ms | 18.68 MB | 109% | 2320.2 KB | 131.671 ms |
| Rust | 32.848 ms | 34.837 ms | 18.68 MB | 99% | 4416.5 KB | 237.549 ms |
| Dart AOT | 42.664 ms | 43.639 ms | 18.68 MB | 100% | 6410.1 KB | 1592.622 ms |
| **Pace (ARC)** | **64.396 ms** | **65.501 ms** | **18.68 MB** | **100%** | **190.7 KB** | **173.287 ms** |
| Java | 101.902 ms | 105.382 ms | 59.43 MB | 235% | N/A | 510.043 ms |
| Python 3.15 | 105.569 ms | 106.165 ms | 18.68 MB | 100% | N/A | N/A |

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
- **Maps (`N=10K`, unseeded splitmix64 in Pace vs SipHash in Rust):** Rust `1.922 ms`, Go `2.490 ms`, **Pace `3.683 ms`**, Dart `4.828 ms`, Python `22.019 ms`, Java `36.073 ms`.
- **String Concat (`N=10K`):** Rust `0.888 ms`, **Pace `1.410 ms`**, Go `1.646 ms`, Dart `2.844 ms`, Python `14.483 ms`, Java `22.253 ms`.
- **Classes (`N=1M`, with `black_box` in Rust to prevent constant-folding):** **Pace `0.922 ms`**, Rust `1.660 ms`, Go `2.294 ms`, Dart `3.294 ms`, Java `29.619 ms`, Python `176.022 ms`.
- **Fibonacci (`N=35`):** **Pace `15.766 ms`**, Rust `26.957 ms`, Go `52.572 ms`, Java `56.443 ms`, Dart `70.747 ms`, Python `1076.343 ms`.
