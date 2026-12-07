// Tuned Go, for the same job as count.go: no struct, no encoding/json.
// encoding/json builds a struct per line through reflection; here we walk the
// bytes looking for the "city" key at top level and compare the value in
// place. Same package, same ~40 lines, no third-party code.
package main

import (
	"bufio"
	"bytes"
	"fmt"
	"os"
)

var key = []byte(`"city":`)

func main() {
	f, err := os.Open(os.Args[1])
	if err != nil {
		panic(err)
	}
	defer f.Close()
	want := []byte(os.Args[2])
	n := 0
	sc := bufio.NewScanner(f)
	sc.Buffer(make([]byte, 1<<20), 1<<24)
	for sc.Scan() {
		line := sc.Bytes()
		i := bytes.Index(line, key)
		if i < 0 {
			continue
		}
		v := line[i+len(key):]
		// strip ASCII space/tab, then the opening quote
		for len(v) > 0 && (v[0] == ' ' || v[0] == '\t') {
			v = v[1:]
		}
		if len(v) == 0 || v[0] != '"' {
			continue
		}
		v = v[1:]
		if len(v) >= len(want)+1 && bytes.Equal(v[:len(want)], want) && v[len(want)] == '"' {
			n++
		}
	}
	fmt.Println(n)
}
