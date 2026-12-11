package main

import (
	"fmt"
	"os"
	"strconv"
	"strings"
)

func extractField(line, key string) string {
	idx := strings.Index(line, key)
	if idx < 0 {
		return ""
	}
	rest := line[idx+len(key):]
	if sp := strings.IndexByte(rest, ' '); sp >= 0 {
		return rest[:sp]
	}
	return rest
}

func main() {
	rawBytes, err := os.ReadFile("data.log")
	if err != nil {
		panic(err)
	}
	lines := strings.Split(string(rawBytes), "\n")
	errorCount := 0
	maxLatency := 0
	svcCounts := make(map[string]int)
	for _, line := range lines {
		if !strings.Contains(line, "LEVEL=ERROR") {
			continue
		}
		errorCount++
		svc := extractField(line, "service=")
		svcCounts[svc]++
		if lat, err := strconv.Atoi(extractField(line, "latency_ms=")); err == nil && lat > maxLatency {
			maxLatency = lat
		}
	}
	fmt.Printf("errors=%d services=%d max_latency=%d\n", errorCount, len(svcCounts), maxLatency)
}
