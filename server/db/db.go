// Package db owns DATA_DIR/mesh.db. SQL appears only in this package.
package db

import (
	"context"
	"database/sql"
	"fmt"
	"strings"

	_ "modernc.org/sqlite"
)

// schema is the only declaration of the current structure: one CREATE statement
// per table and index, with every column the code reads. Open applies it to a
// file that holds no objects yet and compares every other file against it.
// Comments outside a statement are not stored by SQLite, so they stay out of the
// compared text; a comment inside a table would become part of the contract.
const schema = `
-- device：一台设备一行。公钥就是槽位的身份（心跳按它查行，空串不是一种身份）；
-- runtime 是最近一次心跳带来的运行时观测（JSON 原样存，空串表示从没上报过）。
CREATE TABLE device (
    id               INTEGER PRIMARY KEY AUTOINCREMENT,
    public_id        TEXT    NOT NULL UNIQUE,
    name             TEXT    NOT NULL DEFAULT '',
    hostname         TEXT    NOT NULL DEFAULT '',
    pubkey           TEXT    NOT NULL CHECK (pubkey <> ''),
    config_toml      TEXT    NOT NULL DEFAULT '',
    config_hash      TEXT    NOT NULL DEFAULT '',
    created_at       INTEGER NOT NULL DEFAULT 0,
    last_seen_at     INTEGER NOT NULL DEFAULT 0,
    last_ip          TEXT    NOT NULL DEFAULT '',
    last_config_hash TEXT    NOT NULL DEFAULT '',
    last_app_version TEXT    NOT NULL DEFAULT '',
    last_platform    TEXT    NOT NULL DEFAULT '',
    runtime          TEXT    NOT NULL DEFAULT '',
    group_id         INTEGER NOT NULL DEFAULT 0,
    position         INTEGER NOT NULL DEFAULT 0,
    auto_update      INTEGER
);

CREATE TABLE device_group (
    id       INTEGER PRIMARY KEY AUTOINCREMENT,
    name     TEXT    NOT NULL DEFAULT '',
    position INTEGER NOT NULL DEFAULT 0
);

-- 两个槽位认同一把钥匙没有意义：身份唯一。
CREATE UNIQUE INDEX device_pubkey ON device (pubkey);

-- release：没签过的包不上架（signature 非空）；notes 与 auto_update 只对 client
-- 槽位有意义，launcher 行必须留空。
CREATE TABLE release (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    platform    TEXT    NOT NULL,
    slot        TEXT    NOT NULL CHECK (slot IN ('client', 'launcher')),
    version     TEXT    NOT NULL DEFAULT '',
    url         TEXT    NOT NULL DEFAULT '',
    sha256      TEXT    NOT NULL DEFAULT '',
    signature   TEXT    NOT NULL CHECK (signature <> ''),
    notes       TEXT    NOT NULL DEFAULT '',
    auto_update BOOLEAN NOT NULL DEFAULT 0,
    CHECK (slot = 'client' OR (notes = '' AND auto_update = 0))
);

CREATE UNIQUE INDEX release_slot ON release (platform, slot);

-- credential：credential_id 是种子上的标识（uuid4），撤销与续期用；pending 是意图
-- 行，expires_at 只是这条意图的寿命，issued 是种子签好的，expires_at 才是凭据的
-- 到期时间。用一个状态列而不是让 expires_at 兼任哨兵。
CREATE TABLE credential (
    id               INTEGER PRIMARY KEY AUTOINCREMENT,
    credential_id    TEXT    NOT NULL UNIQUE,
    device_public_id TEXT    NOT NULL DEFAULT '',
    state            TEXT    NOT NULL CHECK (state IN ('pending', 'issued', 'revoking')),
    expires_at       INTEGER NOT NULL,
    created_at       INTEGER NOT NULL DEFAULT 0
);

CREATE INDEX credential_device ON credential (device_public_id);
`

// probeTable is the table /readyz writes. It is the only object that may exist
// without being declared in schema, and it is not part of it either: a file that
// never ran a readiness check has no probe table and still opens.
const probeTable = "__probe"

// probeDecl is the probe table's definition as SQLite stores it, and probeCreate
// is the statement that writes it: SQLite drops IF NOT EXISTS from the text it
// keeps in sqlite_master, so a stored probe table is compared against probeDecl
// and created by probeCreate. Both are the same definition, and
// TestProbeDefinitionMatchesItsCreateStatement pins that.
const (
	probeDecl   = "CREATE TABLE " + probeTable + " (id INTEGER PRIMARY KEY AUTOINCREMENT, at INTEGER NOT NULL)"
	probeCreate = "CREATE TABLE IF NOT EXISTS " + probeTable + " (id INTEGER PRIMARY KEY AUTOINCREMENT, at INTEGER NOT NULL)"
)

// DB is the single connection to the SQLite file.
type DB struct {
	conn *sql.DB
}

// Open opens path. A file that holds no objects is initialized from schema; a
// file that already holds any object is only compared against it. The startup
// path therefore never adds a missing table or index and never touches rows:
// changing an existing file is an operator's job, not a side effect of starting.
func Open(path string) (*DB, error) {
	conn, err := sql.Open("sqlite", path)
	if err != nil {
		return nil, fmt.Errorf("open database: %w", err)
	}
	// One file, one connection: WAL still lets /readyz read while a write runs.
	conn.SetMaxOpenConns(1)
	for _, pragma := range []string{
		"PRAGMA journal_mode = WAL",
		"PRAGMA synchronous = FULL",
		"PRAGMA busy_timeout = 5000",
	} {
		if _, err := conn.Exec(pragma); err != nil {
			_ = conn.Close()
			return nil, fmt.Errorf("apply %q: %w", pragma, err)
		}
	}
	empty, err := isEmpty(conn)
	if err != nil {
		_ = conn.Close()
		return nil, err
	}
	if empty {
		if err := createSchema(conn, schema); err != nil {
			_ = conn.Close()
			return nil, err
		}
	}
	d := &DB{conn: conn}
	if err := d.verifySchema(); err != nil {
		_ = conn.Close()
		return nil, err
	}
	return d, nil
}

// Close closes the database file.
func (d *DB) Close() error {
	return d.conn.Close()
}

// isEmpty reports whether the file holds no objects at all, which is what a
// missing file, a zero-byte file and a file opened for the first time share.
func isEmpty(conn *sql.DB) (bool, error) {
	var count int
	if err := conn.QueryRow("SELECT count(*) FROM sqlite_master").Scan(&count); err != nil {
		return false, fmt.Errorf("read schema: %w", err)
	}
	return count == 0, nil
}

// createSchema applies one declaration, statement by statement, in one
// transaction. A file that is not empty fails here instead of being patched; a
// failure part-way through leaves no objects behind, so the next start sees an
// empty file again instead of a half-built one that the check would refuse
// forever.
func createSchema(conn *sql.DB, ddl string) error {
	tx, err := conn.Begin()
	if err != nil {
		return fmt.Errorf("begin schema: %w", err)
	}
	defer func() { _ = tx.Rollback() }()
	for statement := range strings.SplitSeq(ddl, ";") {
		statement = strings.TrimSpace(statement)
		if statement == "" {
			continue
		}
		if _, err := tx.Exec(statement); err != nil {
			return fmt.Errorf("create schema: %w", err)
		}
	}
	if err := tx.Commit(); err != nil {
		return fmt.Errorf("commit schema: %w", err)
	}
	return nil
}

// verifySchema compares the objects declared in schema with the ones the file
// holds. Both sides come from the same DDL: the reference is that DDL applied to
// an in-memory database, so there is no second column list in Go. The comparison
// is the sqlite_master text itself, which holds columns, their order, defaults,
// UNIQUE and CHECK constraints of a table and the definition of an index; no SQL
// is parsed and no attribute is normalised. The pragmas Open applies are
// connection settings rather than stored structure, so nothing else is compared.
// A difference is fatal and is not repaired here.
func (d *DB) verifySchema() error {
	reference, err := schemaReference()
	if err != nil {
		return fmt.Errorf("verify schema: %w", err)
	}
	defer func() { _ = reference.Close() }()
	want, err := schemaObjects(reference)
	if err != nil {
		return fmt.Errorf("verify schema: %w", err)
	}
	got, err := schemaObjects(d.conn)
	if err != nil {
		return fmt.Errorf("verify schema: %w", err)
	}
	if err := compareSchema(want, got); err != nil {
		return fmt.Errorf("database schema does not match db/db.go: %w", err)
	}
	return nil
}

// schemaObject is one row of sqlite_master that takes part in the comparison.
type schemaObject struct {
	Kind   string // table 或 index
	Name   string
	Table  string // 索引所属的表
	Unique bool   // 仅索引
	SQL    string
}

// schemaObjects returns the objects conn holds, in a fixed order. Whether an
// index is UNIQUE is read from PRAGMA index_list instead of its text, because
// that flag decides which extra indexes are allowed.
func schemaObjects(conn *sql.DB) ([]schemaObject, error) {
	objects, err := readObjects(conn)
	if err != nil {
		return nil, err
	}
	for i := range objects {
		if objects[i].Kind != "index" {
			continue
		}
		unique, err := indexUnique(conn, objects[i].Table, objects[i].Name)
		if err != nil {
			return nil, err
		}
		objects[i].Unique = unique
	}
	return objects, nil
}

// readObjects reads sqlite_master to completion before returning, so the pragma
// lookups that follow do not wait for a connection the single-connection file
// cannot hand out.
func readObjects(conn *sql.DB) ([]schemaObject, error) {
	// 内部对象的前缀是字面的 sqlite_：LIKE 里的下划线是通配符，不转义会把
	// sqliteX… 这种用户对象也一起过滤掉，让它们逃过比对。
	rows, err := conn.Query(`SELECT type, name, tbl_name, coalesce(sql, '') FROM sqlite_master WHERE name NOT LIKE 'sqlite\_%' ESCAPE '\' ORDER BY type, name`)
	if err != nil {
		return nil, err
	}
	defer func() { _ = rows.Close() }()
	var objects []schemaObject
	for rows.Next() {
		var object schemaObject
		if err := rows.Scan(&object.Kind, &object.Name, &object.Table, &object.SQL); err != nil {
			return nil, err
		}
		objects = append(objects, object)
	}
	return objects, rows.Err()
}

// indexUnique reports whether the named index is UNIQUE.
func indexUnique(conn *sql.DB, table, index string) (bool, error) {
	rows, err := conn.Query("PRAGMA index_list(" + quoteName(table) + ")")
	if err != nil {
		return false, err
	}
	defer func() { _ = rows.Close() }()
	for rows.Next() {
		var (
			seq, unique, partial int
			name, origin         string
		)
		if err := rows.Scan(&seq, &name, &unique, &origin, &partial); err != nil {
			return false, err
		}
		if name == index {
			return unique != 0, nil
		}
	}
	if err := rows.Err(); err != nil {
		return false, err
	}
	return false, fmt.Errorf("index %s is not listed on table %s", index, table)
}

// quoteName quotes an identifier read from sqlite_master, so a name holding a
// quote cannot break the pragma statement built from it.
func quoteName(name string) string {
	return `"` + strings.ReplaceAll(name, `"`, `""`) + `"`
}

// compareSchema reports the first difference between the declared objects and
// the stored ones. Only two kinds of extra object are allowed: the __probe table
// that /readyz writes, and a plain index, which changes how fast a query runs but
// not which rows a table accepts.
func compareSchema(declared, stored []schemaObject) error {
	byName := make(map[string]schemaObject, len(stored))
	for _, object := range stored {
		byName[object.Name] = object
	}
	declaredNames := make(map[string]struct{}, len(declared))
	for _, object := range declared {
		declaredNames[object.Name] = struct{}{}
		actual, ok := byName[object.Name]
		if !ok {
			switch object.Kind {
			case "table":
				return fmt.Errorf("table %s is missing", object.Name)
			case "index":
				return fmt.Errorf("table %s has no %s %s", object.Table, indexKind(object.Unique), object.Name)
			default:
				return fmt.Errorf("%s %s is missing", object.Kind, object.Name)
			}
		}
		if actual.Kind != object.Kind {
			return fmt.Errorf("%s %s is stored as a %s", object.Name, object.Kind, actual.Kind)
		}
		if difference := definitionDifference(object.SQL, actual.SQL); difference != "" {
			return fmt.Errorf("%s %s: %s", object.Kind, object.Name, difference)
		}
	}
	for _, object := range stored {
		if _, ok := declaredNames[object.Name]; ok {
			continue
		}
		switch {
		case object.Kind == "table" && object.Name == probeTable:
			// /readyz 的探针表由运行时写入，不在声明里，但它的定义仍要核对：
			// 结构不同时探针写入会撞上另一套约束，而那与「库可用」是两件事。
			if difference := definitionDifference(probeDecl, object.SQL); difference != "" {
				return fmt.Errorf("table %s: %s", probeTable, difference)
			}
		case object.Kind == "index" && !object.Unique:
			// 普通索引只影响查询速度，不改变表接受的数据。
		case object.Kind == "index":
			return fmt.Errorf("table %s has an undeclared unique index %s", object.Table, object.Name)
		default:
			return fmt.Errorf("%s %s is not declared in db/db.go", object.Kind, object.Name)
		}
	}
	return nil
}

func indexKind(unique bool) string {
	if unique {
		return "unique index"
	}
	return "index"
}

// definitionDifference describes the first line where the stored definition
// departs from the declaration. The contract is byte equality, so a difference
// in a comment inside the statement, keyword case or the whitespace around a
// comma is reported like any other.
func definitionDifference(want, got string) string {
	wantLines := strings.Split(want, "\n")
	gotLines := strings.Split(got, "\n")
	for i := 0; i < len(wantLines) || i < len(gotLines); i++ {
		switch {
		case i >= len(gotLines):
			return fmt.Sprintf("missing line %q", wantLines[i])
		case i >= len(wantLines):
			return fmt.Sprintf("unexpected line %q", gotLines[i])
		case wantLines[i] != gotLines[i]:
			return fmt.Sprintf("line %q, want %q", gotLines[i], wantLines[i])
		}
	}
	return ""
}

// schemaReference builds the declared schema in an in-memory database and
// returns it. SQLite itself parses the same DDL the real file is compared
// against, so there is no second column list in Go to keep in sync.
func schemaReference() (*sql.DB, error) {
	conn, err := sql.Open("sqlite", ":memory:")
	if err != nil {
		return nil, err
	}
	conn.SetMaxOpenConns(1)
	if err := createSchema(conn, schema); err != nil {
		_ = conn.Close()
		return nil, err
	}
	return conn, nil
}

// Probe proves that the file is readable and writable by writing to and
// deleting from the __probe table (the /readyz check).
func (d *DB) Probe(ctx context.Context) error {
	if _, err := d.conn.ExecContext(ctx, probeCreate); err != nil {
		return fmt.Errorf("create %s: %w", probeTable, err)
	}
	tx, err := d.conn.BeginTx(ctx, nil)
	if err != nil {
		return fmt.Errorf("begin %s: %w", probeTable, err)
	}
	if _, err := tx.ExecContext(ctx, "INSERT INTO "+probeTable+" (at) VALUES (?)", nowUnix()); err != nil {
		_ = tx.Rollback()
		return fmt.Errorf("write %s: %w", probeTable, err)
	}
	if _, err := tx.ExecContext(ctx, "DELETE FROM "+probeTable); err != nil {
		_ = tx.Rollback()
		return fmt.Errorf("delete %s: %w", probeTable, err)
	}
	if err := tx.Commit(); err != nil {
		return fmt.Errorf("commit %s: %w", probeTable, err)
	}
	return nil
}
