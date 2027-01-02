// Asks a server for items over many connections at once and times each answer.
//
//	load <port> <connections> <seconds> <silent connections>
//
// Each connection stays open and asks again when its answer is complete. The
// answers of the first second are not counted. It prints the number of answers,
// the seconds they took, and the 50th and 99th percentile and the largest of
// their times in nanoseconds.
package main

import (
	"bufio"
	"fmt"
	"io"
	"net"
	"os"
	"runtime"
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
	dial := func() net.Conn {
		for try := 0; ; try++ {
			conn, err := net.Dial("tcp", "127.0.0.1:"+os.Args[1])
			if err == nil {
				return conn
			}
			if try == 20 {
				fail(err)
			}
			time.Sleep(50 * time.Millisecond)
		}
	}
	quiet := make([]net.Conn, silent)
	for k := range quiet {
		quiet[k] = dial()
	}
	busy := make([]net.Conn, connections)
	for k := range busy {
		busy[k] = dial()
	}
	begin := time.Now().Add(time.Second)
	end := begin.Add(time.Duration(seconds) * time.Second)
	all := make(chan []int64)
	for c := range connections {
		go func() {
			conn := busy[c]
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
	runtime.KeepAlive(quiet)
	slices.Sort(times)
	fmt.Println(len(times), seconds, times[len(times)/2], times[len(times)*99/100], times[len(times)-1])
}
