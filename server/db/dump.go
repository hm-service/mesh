package db

import (
	"database/sql"
	"fmt"
	"strings"
)

// InitSQL returns the declaration, which is what a new file is built from.
func InitSQL() string {
	return strings.TrimSpace(schema) + "\n"
}

// RebuildSQL returns a script that rebuilds the named tables from the current
// declaration and keeps their rows: the old table is renamed aside, the declared
// CREATE statement is applied, every declared column is copied by name, the old
// table is dropped, the declared indexes are created again, and the stored
// definitions are compared with the declaration before the transaction commits.
// The deploy window runs the generated script, so it cannot describe a different
// structure than Open checks for.
//
// 一个事务本身不保证回滚：sqlite3 遇到失败语句默认继续往下执行，走到 COMMIT 就把
// 半成品写进库里。脚本因此自己带上 `.bail on`——CLI 停在第一条失败语句上退出，
// 未提交的事务随连接关闭回滚；末尾那一关再确认库里存的确实就是声明。
func RebuildSQL(tables []string) (string, error) {
	reference, err := schemaReference()
	if err != nil {
		return "", err
	}
	defer func() { _ = reference.Close() }()
	objects, err := schemaObjects(reference)
	if err != nil {
		return "", err
	}
	byName := make(map[string]schemaObject, len(objects))
	for _, object := range objects {
		byName[object.Name] = object
	}
	var out strings.Builder
	fmt.Fprintf(&out, "-- 由 `go run ./tools/schemadump -rebuild %s` 生成，不要手改。\n", strings.Join(tables, ","))
	out.WriteString("-- 用法（停服窗口内）：sqlite3 mesh.db < 本脚本\n")
	out.WriteString("-- 逐列点名复制，列顺序取自声明。.bail on 让 CLI 停在第一条失败语句上退出：\n")
	out.WriteString("-- 事务只是分组，它不会阻止 COMMIT 把半成品写进库里，而未提交的事务随连接\n")
	out.WriteString("-- 关闭回滚。末尾逐条比对库里的定义与声明，任何一处不一致都会让事务回滚。\n")
	out.WriteString(".bail on\nPRAGMA foreign_keys = OFF;\nBEGIN;\n")
	for _, table := range tables {
		object, ok := byName[table]
		if !ok || object.Kind != "table" {
			return "", fmt.Errorf("table %s is not declared in db/db.go", table)
		}
		columns, err := tableColumnNames(reference, table)
		if err != nil {
			return "", err
		}
		out.WriteString("\n")
		// 旧表的索引先删掉：改名之后索引跟着旧表走，名字会占住新表要建的同名索引。
		for _, index := range objects {
			if index.Kind == "index" && index.Table == table {
				fmt.Fprintf(&out, "DROP INDEX %s;\n", index.Name)
			}
		}
		fmt.Fprintf(&out, "ALTER TABLE %s RENAME TO %s_old;\n", table, table)
		fmt.Fprintf(&out, "%s;\n", object.SQL)
		out.WriteString(insertStatement(table, table+"_old", columns))
		fmt.Fprintf(&out, "DROP TABLE %s_old;\n", table)
		for _, index := range objects {
			if index.Kind == "index" && index.Table == table {
				fmt.Fprintf(&out, "%s;\n", index.SQL)
			}
		}
	}
	// 校验只在库里的原文与声明不一致时插入一行；那一行违反 CHECK，整笔事务回滚。
	out.WriteString("\n-- 结构必须与声明逐字一致才允许提交。\n")
	out.WriteString("CREATE TEMP TABLE _rebuild_verify (mismatch TEXT NOT NULL CHECK (mismatch = ''));\n")
	for _, table := range tables {
		fmt.Fprint(&out, verifyStatement(byName[table]))
		for _, index := range objects {
			if index.Kind == "index" && index.Table == table {
				fmt.Fprint(&out, verifyStatement(index))
			}
		}
	}
	out.WriteString("DROP TABLE _rebuild_verify;\n\nCOMMIT;\nPRAGMA foreign_keys = ON;\n")
	return out.String(), nil
}

// verifyStatement 生成一条语句：库里这段原文与声明不一致就插入一行，插入的值不为
// 空串，于是撞上临时表上的 CHECK。表被改成别的形状、索引没建回来、语句被手工改过
// 都落在这一关里。
func verifyStatement(object schemaObject) string {
	return fmt.Sprintf(
		"INSERT INTO _rebuild_verify (mismatch)\nSELECT %s\nWHERE (SELECT sql FROM sqlite_master WHERE type = %s AND name = %s) IS NOT %s;\n",
		sqlLiteral(object.Name+" 的定义与声明不一致"), sqlLiteral(object.Kind), sqlLiteral(object.Name), sqlLiteral(object.SQL))
}

// sqlLiteral 按 SQL 的规则写字符串字面量：单引号双写，换行原样保留。
func sqlLiteral(s string) string {
	return "'" + strings.ReplaceAll(s, "'", "''") + "'"
}

// insertStatement copies every declared column from source into target. The
// columns are named in declaration order: the old file may hold the same
// columns in another order, and SELECT * would put the values in the wrong ones.
func insertStatement(target, source string, columns []string) string {
	var out strings.Builder
	out.WriteString(columnsClause(fmt.Sprintf("INSERT INTO %s (", target), columns, ")\n"))
	out.WriteString(columnsClause("SELECT ", columns, fmt.Sprintf("\nFROM %s;\n", source)))
	return out.String()
}

// columnsClause writes columns after lead, wrapping before column 88 and
// aligning continuation lines under the first column.
func columnsClause(lead string, columns []string, tail string) string {
	var out strings.Builder
	out.WriteString(lead)
	line := len(lead)
	for i, column := range columns {
		token := column
		if i < len(columns)-1 {
			token += ","
		}
		if i > 0 {
			if line+1+len(token) > 88 {
				out.WriteString("\n" + strings.Repeat(" ", len(lead)))
				line = len(lead)
			} else {
				out.WriteString(" ")
				line++
			}
		}
		out.WriteString(token)
		line += len(token)
	}
	out.WriteString(tail)
	return out.String()
}

// tableColumnNames returns the columns of table in declaration order.
func tableColumnNames(conn *sql.DB, table string) ([]string, error) {
	rows, err := conn.Query("PRAGMA table_info(" + quoteName(table) + ")")
	if err != nil {
		return nil, err
	}
	defer func() { _ = rows.Close() }()
	var names []string
	for rows.Next() {
		var (
			cid, notNull, pk int
			name, ctype      string
			dflt             any
		)
		if err := rows.Scan(&cid, &name, &ctype, &notNull, &dflt, &pk); err != nil {
			return nil, err
		}
		names = append(names, name)
	}
	return names, rows.Err()
}
