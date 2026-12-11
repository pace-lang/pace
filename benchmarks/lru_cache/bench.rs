use std::collections::HashMap;

struct CacheEntry {
    _key: String,
    _value: String,
    hits: i64,
}

fn main() {
    let cap = 2048usize;
    let ops = 200_000i64;
    let mut map: HashMap<String, CacheEntry> = HashMap::with_capacity(cap * 2);
    let mut ring: Vec<String> = vec![String::new(); cap];

    let mut ring_idx = 0usize;
    let mut count = 0usize;
    let mut hits = 0i64;
    let mut misses = 0i64;
    let mut checksum = 0i64;

    for i in 0..ops {
        let idx = if i % 3 == 0 {
            (i * 2654435761) % 4096
        } else {
            (i * 2654435761) % 1024
        };
        let k = format!("k_{}", idx);
        if let Some(entry) = map.get_mut(&k) {
            entry.hits += 1;
            hits += 1;
            checksum += entry.hits;
        } else {
            misses += 1;
            if count == cap {
                map.remove(&ring[ring_idx]);
            } else {
                count += 1;
            }
            ring[ring_idx] = k.clone();
            ring_idx = (ring_idx + 1) % cap;
            let value = format!("val_{}_{}", i, idx);
            map.insert(k.clone(), CacheEntry { _key: k, _value: value, hits: 1 });
        }
    }

    println!("hits={} misses={} checksum={}", hits, misses, checksum);
}
