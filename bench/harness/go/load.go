// Asks a server for items over many connections at once and times each answer.
//
//	load <port> <connections> <seconds> <silent>
//
// Each connection stays open and asks again when its answer is complete. The
// answers of the first second are not counted. It prints the number of answers,
// the seconds they took, and the 50th and 99th percentile and the largest of
// their times in nanoseconds. Before the first question it opens <silent> more
// connections, which ask nothing and stay open.
package main

import (
	"bufio"
	"fmt"
	"io"
	"net"
	"os"
	"slices"
	"strconv"
	"strings"
	"time"
)

func fail(err error) {
	fmt.Fprintln(os.Stderr, "load:", err)
	os.Exit(1)
}

// Reads one answer and drops its body.
func answer(in *bufio.Reader) error {
	status, err := in.ReadString('\n')
	if err != nil {
		return err
	}
	if !strings.Contains(status, " 200") {
		return fmt.Errorf("the server answered %q", status)
	}
	size := -1
	for {
		line, err := in.ReadSlice('\n')
		if err != nil {
			return err
		}
		if len(line) <= 2 {
			break
		}
		if len(line) > 15 && strings.EqualFold(string(line[:15]), "content-length:") {
			if size, err = strconv.Atoi(strings.TrimSpace(string(line[15:]))); err != nil {
				return err
			}
		}
	}
	if size < 0 {
		return fmt.Errorf("an answer without a length")
	}
	_, err = io.CopyN(io.Discard, in, int64(size))
	return err
}

func main() {
	connections, _ := strconv.Atoi(os.Args[2])
	seconds, _ := strconv.Atoi(os.Args[3])
	silent, _ := strconv.Atoi(os.Args[4])
	address := "127.0.0.1:" + os.Args[1]
	quiet := make([]net.Conn, silent)
	for i := range quiet {
		conn, err := net.Dial("tcp", address)
		if err != nil {
			fail(err)
		}
		quiet[i] = conn
	}
	begin := time.Now().Add(time.Second)
	end := begin.Add(time.Duration(seconds) * time.Second)
	all := make(chan []int64)
	for c := range connections {
		go func() {
			conn, err := net.Dial("tcp", address)
			if err != nil {
				fail(err)
			}
			defer conn.Close()
			in := bufio.NewReader(conn)
			ask := fmt.Appendf(nil, "GET /items/%d HTTP/1.1\r\nHost: localhost\r\n\r\n", 1000+c)
			var times []int64
			for start := time.Now(); start.Before(end); start = time.Now() {
				if _, err := conn.Write(ask); err != nil {
					fail(err)
				}
				if err := answer(in); err != nil {
					fail(err)
				}
				if start.After(begin) {
					times = append(times, time.Since(start).Nanoseconds())
				}
			}
			all <- times
		}()
	}
	var times []int64
	for range connections {
		times = append(times, <-all...)
	}
	slices.Sort(times)
	for _, conn := range quiet {
		conn.Close()
	}
	fmt.Println(len(times), seconds, times[len(times)/2], times[len(times)*99/100], times[len(times)-1])
}
