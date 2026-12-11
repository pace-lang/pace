# Pace v0.1.0 Benchmarks

*Tested on **AMD Ryzen 7 7730U with Radeon Graphics**, **15GiB RAM**, **Linux x86_64** (`pace_bench.py --warmups 2 --iterations 5`).*  
*Toolchains: `pace 0.1.0` (C11 `-O3`, `mimalloc`), `rustc 1.100.1`, `zig 0.17.1`, `go1.27.4`, `javac 27.0.1`, `Dart SDK 3.14.0`, `Python 3.15.2`.*

---

## Real-World Workloads (Observed)

### 1. Actor Fanout (`8 Workers x 12.5K Tasks = 100K Tasks`)
| Language | Median Time | p99 Time | Peak Memory | CPU Usage | Binary Size | Compile Time |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| Go (`goroutines + chan`) | 1.408 ms | 1.497 ms | 18.09 MB | 121% | 2300.2 KB | 131.441 ms |
| Rust (`std::thread + mpsc`) | 1.834 ms | 2.089 ms | 18.09 MB | 266% | 4491.7 KB | 294.789 ms |
| **Pace (`actor` pool)** | **1.940 ms** | **2.581 ms** | **18.09 MB** | **150%** | **184.2 KB** | **136.806 ms** |
| Dart (`Isolate.run`) | 3.606 ms | 4.279 ms | 18.09 MB | 153% | 6560.3 KB | 1659.962 ms |
| Java (`VirtualThread`) | 42.250 ms | 44.581 ms | 42.28 MB | 242% | N/A | 557.814 ms |

### 2. CLI Log Grep (`2.3MB / 30K Structured Lines`)
| Language | Median Time | p99 Time | Peak Memory | CPU Usage | Binary Size | Compile Time |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| Rust | 4.606 ms | 4.965 ms | 18.09 MB | 97% | 4418.5 KB | 211.975 ms |
| Go | 6.870 ms | 7.170 ms | 18.09 MB | 117% | 2451.5 KB | 134.254 ms |
| **Pace** | **14.609 ms** | **15.088 ms** | **18.09 MB** | **99%** | **193.9 KB** | **157.760 ms** |
| Dart AOT | 21.180 ms | 21.681 ms | 18.09 MB | 104% | 6450.5 KB | 1474.824 ms |
| Python 3.15 | 24.566 ms | 26.380 ms | 18.09 MB | 99% | N/A | N/A |

### 3. JSON 1MB Pipeline (`microsoftedge/Demos/json-dummy-data/1MB.json`, 3,168 records)
| Language | Median Time | p99 Time | Peak Memory | CPU Usage | Binary Size | Compile Time |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| Go (`encoding/json`) | 11.350 ms | 11.693 ms | 18.09 MB | 120% | 3834.4 KB | 166.587 ms |
| Dart AOT (`dart:convert`) | 15.977 ms | 16.609 ms | 18.09 MB | 102% | 6476.3 KB | 1520.838 ms |
| **Pace (`std.json`)** | **16.959 ms** | **18.007 ms** | **26.65 MB** | **99%** | **261.6 KB** | **1361.698 ms** |
| Python 3.15 (`json`) | 29.626 ms | 31.143 ms | 18.09 MB | 99% | N/A | N/A |

### 4. Object Churn Cache (`200K Ops / 2048 Cap`, ARC vs Tracing GC)
| Language | Median Time | p99 Time | Peak Memory | CPU Usage | Binary Size | Compile Time |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| Go | 27.711 ms | 29.139 ms | 18.09 MB | 109% | 2320.2 KB | 117.551 ms |
| Rust | 30.187 ms | 31.565 ms | 18.09 MB | 99% | 4416.5 KB | 220.822 ms |
| Dart AOT | 41.587 ms | 42.662 ms | 18.09 MB | 100% | 6410.1 KB | 1488.954 ms |
| **Pace (ARC)** | **60.411 ms** | **61.009 ms** | **18.09 MB** | **100%** | **189.7 KB** | **158.641 ms** |
| Java | 89.695 ms | 93.250 ms | 59.69 MB | 246% | N/A | 458.904 ms |
| Python 3.15 | 99.052 ms | 99.950 ms | 18.21 MB | 100% | N/A | N/A |

### 5. SQLite C FFI (`10K Inserts + Indexed Query`)
| Language | Median Time | p99 Time | Peak Memory | CPU Usage | Binary Size | Compile Time |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| **Pace (`@link sqlite3`)** | **7.905 ms** | **8.029 ms** | **18.21 MB** | **98%** | **185.9 KB** | **153.813 ms** |
| Dart AOT (`dart:ffi`) | 11.615 ms | 12.513 ms | 18.21 MB | 99% | 6428.7 KB | 1494.026 ms |
| Python 3.15 (`sqlite3`) | 31.370 ms | 32.620 ms | 18.21 MB | 99% | N/A | N/A |

### 6. HTTP JSON Server (`400 Requests / 16 Concurrency`, Python `urllib` Harness)
- **Pace (`std.http`):** ~212 ms total wall time (client-bound by Python `urllib` connection setup; Go ~216 ms, Dart ~225 ms). *(High-concurrency `wrk`/keep-alive stress test needed after Milestone 2 replaces `net.c` `1 ms` polling with `epoll`/`kqueue`/IOCP.)*

---

## Baseline Microbenchmarks (Reference Only)

- **Startup Time:** Zig `0.755 ms`, **Pace `1.486 ms`**, Rust `1.755 ms`, Go `2.213 ms`, Dart `3.128 ms`, Python `21.567 ms`, Java `34.028 ms`.
- **Maps (`N=10K`, unseeded splitmix64 in Pace vs SipHash in Rust):** Zig `1.424 ms`, Rust `2.195 ms`, **Pace `2.718 ms`**, Dart `3.542 ms`, Go `3.628 ms`.
- **String Concat (`N=10K`):** Rust `1.367 ms`, **Pace `1.755 ms`**, Go `2.445 ms`, Dart `2.933 ms`.
- **Classes (`N=1M`, primitive-only stack-promoted):** Rust `0.762 ms`, **Pace `0.888 ms`**, Go `1.947 ms`, Dart `3.023 ms`.
- **Fibonacci (`N=35`):** **Pace `17.232 ms`**, Rust `27.009 ms`, Zig `27.075 ms`, Go `49.157 ms`, Java `59.246 ms`, Dart `69.533 ms`.
