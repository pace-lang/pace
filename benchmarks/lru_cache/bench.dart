class CacheEntry {
  final String key;
  final String value;
  int hits;
  CacheEntry(this.key, this.value, this.hits);
}

void main() {
  const cap = 2048;
  const ops = 200000;
  final map = <String, CacheEntry>{};
  final ring = List<String>.filled(cap, '');

  var ringIdx = 0;
  var count = 0;
  var hits = 0;
  var misses = 0;
  var checksum = 0;

  for (var i = 0; i < ops; i++) {
    final idx = (i % 3 == 0)
        ? (i * 2654435761) % 4096
        : (i * 2654435761) % 1024;
    final k = 'k_$idx';
    final entry = map[k];
    if (entry != null) {
      entry.hits += 1;
      hits += 1;
      checksum += entry.hits;
    } else {
      misses += 1;
      if (count == cap) {
        map.remove(ring[ringIdx]);
      } else {
        count += 1;
      }
      ring[ringIdx] = k;
      ringIdx = (ringIdx + 1) % cap;
      map[k] = CacheEntry(k, 'val_${i}_$idx', 1);
    }
  }

  print('hits=$hits misses=$misses checksum=$checksum');
}
