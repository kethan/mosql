// Read an NDJSON file and count rows whose "city" equals argv[2].
// The obvious way to write it in Go: bufio.Scanner + encoding/json.
package main

import (
	"bufio"
	"encoding/json"
	"fmt"
	"os"
)

func main() {
	f, err := os.Open(os.Args[1])
	if err != nil {
		panic(err)
	}
	defer f.Close()
	want := os.Args[2]
	n := 0
	sc := bufio.NewScanner(f)
	sc.Buffer(make([]byte, 1<<20), 1<<24)
	for sc.Scan() {
		var row struct {
			City string `json:"city"`
		}
		if json.Unmarshal(sc.Bytes(), &row) == nil && row.City == want {
			n++
		}
	}
	fmt.Println(n)
}
