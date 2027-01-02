// A transcription of examples/allcores.vyrn: a goroutine per core, each taking
// the next row that none has. N is the first argument.
package main

import (
	"fmt"
	"os"
	"runtime"
	"strconv"
	"sync"
	"sync/atomic"
)

func stepsAt(x, y float64) int64 {
	a, b := 0.0, 0.0
	for step := int64(0); step < 500; step++ {
		aa, bb := a*a, b*b
		if aa+bb > 4.0 {
			return step
		}
		b = float64(2.0*a*b) + y
		a = float64(aa-bb) + x
	}
	return 500
}

func main() {
	size := 100
	if len(os.Args) > 1 {
		size, _ = strconv.Atoi(os.Args[1])
	}
	var next, total atomic.Int64
	var all sync.WaitGroup
	for range runtime.NumCPU() {
		all.Add(1)
		go func() {
			defer all.Done()
			sum := int64(0)
			for {
				row := int(next.Add(1)) - 1
				if row >= size {
					break
				}
				y := 2.0*float64(row)/float64(size) - 1.0
				for x := range size {
					sum += stepsAt(3.0*float64(x)/float64(size)-2.0, y)
				}
			}
			total.Add(sum)
		}()
	}
	all.Wait()
	fmt.Println("steps", total.Load())
}
