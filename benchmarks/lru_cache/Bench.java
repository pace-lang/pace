import java.util.HashMap;

public class Bench {
    static final class CacheEntry {
        final String key;
        final String value;
        long hits;
        CacheEntry(String key, String value, long hits) {
            this.key = key;
            this.value = value;
            this.hits = hits;
        }
    }

    public static void main(String[] args) {
        final int cap = 2048;
        final int ops = 200000;
        HashMap<String, CacheEntry> map = new HashMap<>(cap * 2);
        String[] ring = new String[cap];

        int ringIdx = 0;
        int count = 0;
        long hits = 0;
        long misses = 0;
        long checksum = 0;

        for (long i = 0; i < ops; i++) {
            long idx = (i % 3 == 0)
                ? (i * 2654435761L) % 4096L
                : (i * 2654435761L) % 1024L;
            String k = "k_" + idx;
            CacheEntry entry = map.get(k);
            if (entry != null) {
                entry.hits++;
                hits++;
                checksum += entry.hits;
            } else {
                misses++;
                if (count == cap) {
                    map.remove(ring[ringIdx]);
                } else {
                    count++;
                }
                ring[ringIdx] = k;
                ringIdx = (ringIdx + 1) % cap;
                map.put(k, new CacheEntry(k, "val_" + i + "_" + idx, 1));
            }
        }

        System.out.println("hits=" + hits + " misses=" + misses + " checksum=" + checksum);
    }
}
