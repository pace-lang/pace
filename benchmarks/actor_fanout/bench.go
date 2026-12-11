package main

import (
	"fmt"
	"sync"
)

type task struct {
	start int
	count int
}

func main() {
	chans := make([]chan task, 8)
	results := make([]int, 8)
	var wg sync.WaitGroup
	wg.Add(8)

	for w := 0; w < 8; w++ {
		ch := make(chan task, 128)
		chans[w] = ch
		go func(id int, c chan task) {
			defer wg.Done()
			acc := 0
			for t := range c {
				localSum := 0
				for i := 0; i < t.count; i++ {
					localSum += (t.start + i) % 97
				}
				acc += localSum
			}
			results[id] = acc
		}(w, ch)
	}

	const totalTasks = 100000
	const batch = 100
	for i := 0; i < totalTasks; i += batch {
		chans[(i/batch)%8] <- task{start: i, count: batch}
	}
	for _, ch := range chans {
		close(ch)
	}
	wg.Wait()

	sum := 0
	for _, r := range results {
		sum += r
	}
	fmt.Println(sum)
}
