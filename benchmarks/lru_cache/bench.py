class CacheEntry:
    __slots__ = ("key", "value", "hits")

    def __init__(self, key: str, value: str, hits: int):
        self.key = key
        self.value = value
        self.hits = hits


def main():
    cap = 2048
    ops = 200000
    m = {}
    ring = [""] * cap

    ring_idx = 0
    count = 0
    hits = 0
    misses = 0
    checksum = 0

    for i in range(ops):
        idx = (i * 2654435761) % 4096 if i % 3 == 0 else (i * 2654435761) % 1024
        k = f"k_{idx}"
        entry = m.get(k)
        if entry is not None:
            entry.hits += 1
            hits += 1
            checksum += entry.hits
        else:
            misses += 1
            if count == cap:
                del m[ring[ring_idx]]
            else:
                count += 1
            ring[ring_idx] = k
            ring_idx = (ring_idx + 1) % cap
            m[k] = CacheEntry(k, f"val_{i}_{idx}", 1)

    print(f"hits={hits} misses={misses} checksum={checksum}")


if __name__ == "__main__":
    main()
