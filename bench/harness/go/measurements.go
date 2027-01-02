// A transcription of examples/measurements.vyrn. Lines come on standard input.
package main

import (
	"bufio"
	"bytes"
	"fmt"
	"os"
	"slices"
)

type station struct {
	low, high, sum, count int64
}

func tenths(text []byte) int64 {
	n := int64(0)
	for _, b := range text {
		if b >= '0' && b <= '9' {
			n = n*10 + int64(b-'0')
		}
	}
	if len(text) > 0 && text[0] == '-' {
		return -n
	}
	return n
}

func degrees(t int64) string {
	sign := ""
	if t < 0 {
		sign, t = "-", -t
	}
	return fmt.Sprintf("%s%d.%d", sign, t/10, t%10)
}

func mean(s *station) int64 {
	a, b := s.sum*2+s.count, s.count*2
	if a%b < 0 {
		return a/b - 1
	}
	return a / b
}

func main() {
	stations := map[string]*station{}
	lines := bufio.NewScanner(os.Stdin)
	for lines.Scan() {
		name, text, found := bytes.Cut(lines.Bytes(), []byte(";"))
		if !found {
			continue
		}
		t := tenths(text)
		s := stations[string(name)]
		if s == nil {
			s = &station{low: t, high: t}
			stations[string(name)] = s
		}
		s.low = min(s.low, t)
		s.high = max(s.high, t)
		s.sum += t
		s.count++
	}
	names := make([]string, 0, len(stations))
	for name := range stations {
		names = append(names, name)
	}
	slices.Sort(names)
	out := bufio.NewWriter(os.Stdout)
	defer out.Flush()
	for _, name := range names {
		s := stations[name]
		fmt.Fprintln(out, name, degrees(s.low), degrees(mean(s)), degrees(s.high))
	}
}
