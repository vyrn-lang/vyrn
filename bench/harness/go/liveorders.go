// A transcription of bench/harness/vyrn/liveorders.vyrn. N is the first argument.
package main

import (
	"fmt"
	"os"
	"slices"
	"strconv"
	"time"
)

type order struct {
	id    int64
	buyer string
	items []int64
}

func orderOf(id int64) order {
	return order{id, "buyer " + strconv.FormatInt(id%9973, 10), []int64{id % 7, id % 11, id % 13, id % 17}}
}

func main() {
	n := 10
	if len(os.Args) > 1 {
		n, _ = strconv.Atoi(os.Args[1])
	}
	size := int64(n) * 1000
	live := make([]order, 0, size)
	for id := range size {
		live = append(live, orderOf(id))
	}
	times := make([]int64, 0, n*3)
	sum, next := int64(0), size
	for range n * 3 {
		start := time.Now()
		for range 1000 {
			at := next % size
			sum += live[at].items[2] + int64(len(live[at].buyer))
			live[at] = orderOf(next)
			next++
		}
		times = append(times, time.Since(start).Nanoseconds())
	}
	fmt.Println("sum", sum)
	slices.Sort(times)
	fmt.Fprintf(os.Stderr, "step p50 %d p999 %d max %d ns\n", times[len(times)/2], times[len(times)*999/1000], times[len(times)-1])
}
