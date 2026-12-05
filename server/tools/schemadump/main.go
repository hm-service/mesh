// Command schemadump prints the schema declared in package db: the statements
// that initialize a new file, or the script that rebuilds named tables and keeps
// their rows. The deploy window runs the generated script.
//
//	go run ./tools/schemadump
//	go run ./tools/schemadump -rebuild device,release -o ../build/rebuild-device-release.sql
package main

import (
	"flag"
	"fmt"
	"os"
	"strings"

	"mesh-server/db"
)

func main() {
	rebuild := flag.String("rebuild", "", "逗号分隔的表名：打印重建这些表并保留数据的 SQL")
	output := flag.String("o", "", "写入文件而不是标准输出")
	flag.Parse()
	if flag.NArg() > 0 {
		fail("unexpected arguments: " + strings.Join(flag.Args(), " "))
	}
	text := db.InitSQL()
	if *rebuild != "" {
		names := strings.Split(*rebuild, ",")
		for i := range names {
			names[i] = strings.TrimSpace(names[i])
		}
		var err error
		text, err = db.RebuildSQL(names)
		if err != nil {
			fail(err.Error())
		}
	}
	if *output == "" {
		fmt.Print(text)
		return
	}
	if err := os.WriteFile(*output, []byte(text), 0o644); err != nil {
		fail(err.Error())
	}
}

func fail(message string) {
	fmt.Fprintln(os.Stderr, "schemadump: "+message)
	os.Exit(2)
}
