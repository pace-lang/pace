package main

import (
	"fmt"
	"strconv"
)

type CacheEntry struct {
	key   string
	value string
	hits  int64
}

func main() {
	const capSize = 2048
	const ops = 200000
	m := make(map[string]*CacheEntry, capSize*2)
	ring := make([]string, capSize)

	ringIdx := 0
	count := 0
	var hits int64
	var misses int64
	var checksum int64

	for i := int64(0); i < ops; i++ {
		idx := (i * 2654435761) % 1024
		if i%3 == 0 {
			idx = (i * 2654435761) % 4096
		}
		k := "k_" + strconv.FormatInt(idx, 10)
		if entry, ok := m[k]; ok {
			entry.hits++
			hits++
			checksum += entry.hits
		} else {
			misses++
			if count == capSize {
				delete(m, ring[ringIdx])
			} else {
				count++
			}
			ring[ringIdx] = k
			ringIdx = (ringIdx + 1) % capSize
			m[k] = &CacheEntry{
				key:   k,
				value: "val_" + strconv.FormatInt(i, 10) + "_" + strconv.FormatInt(idx, 10),
				hits:  1,
			}
		}
	}

	fmt.Printf("hits=%d misses=%d checksum=%d\n", hits, misses, checksum)
}
