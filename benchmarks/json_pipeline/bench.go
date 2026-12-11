package main

import (
	"encoding/json"
	"fmt"
	"os"
)

func main() {
	raw, err := os.ReadFile("data_1mb.json")
	if err != nil {
		panic(err)
	}
	var items []map[string]any
	if err := json.Unmarshal(raw, &items); err != nil {
		panic(err)
	}
	matched := 0
	langCounts := make(map[string]int)
	for _, obj := range items {
		ver, _ := obj["version"].(float64)
		if ver >= 5.0 {
			matched++
			lang, _ := obj["language"].(string)
			if lang == "" {
				lang = "unknown"
			}
			langCounts[lang]++
		}
	}
	out, _ := json.Marshal(map[string]int{"matched": matched, "languages": len(langCounts)})
	fmt.Println(string(out))
}
