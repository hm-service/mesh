package db

import (
	"context"
	"database/sql"
	"fmt"
	"path/filepath"
	"strings"
	"testing"
)

// createFileDB writes path from ddl, statement by statement: the way an operator
// rebuilding a table by hand would leave it.
func createFileDB(t *testing.T, path, ddl string) {
	t.Helper()
	conn, err := sql.Open("sqlite", path)
	if err != nil {
		t.Fatalf("open %s: %v", path, err)
	}
	t.Cleanup(func() { _ = conn.Close() })
	conn.SetMaxOpenConns(1)
	for statement := range strings.SplitSeq(ddl, ";") {
		statement = strings.TrimSpace(statement)
		if statement == "" {
			continue
		}
		if _, err := conn.Exec(statement); err != nil {
			t.Fatalf("apply %q: %v", statement, err)
		}
	}
}

// runScript executes a generated script the way the sqlite3 CLI does with
// .bail on: dot commands and whole-line comments are skipped, and the first
// failing statement stops the script and rolls the open transaction back. That
// is exactly what the generated rebuild script relies on, so the failure paths
// below are the ones an operator would hit.
func runScript(t *testing.T, path, script string) error {
	t.Helper()
	conn, err := sql.Open("sqlite", path)
	if err != nil {
		t.Fatalf("open %s: %v", path, err)
	}
	defer func() { _ = conn.Close() }()
	conn.SetMaxOpenConns(1)
	for _, statement := range splitScript(t, script) {
		if _, err := conn.Exec(statement); err != nil {
			// CLI 的 .bail on 由连接关闭完成同一步：未提交的事务随连接一起回滚。
			_, _ = conn.Exec("ROLLBACK")
			return err
		}
	}
	return nil
}

// splitScript cuts a script into statements, dropping the dot commands and the
// whole-line comments the CLI would consume. The generated statements hold no
// comment inside themselves, so a line that starts with -- is always a comment.
func splitScript(t *testing.T, script string) []string {
	t.Helper()
	var (
		statements []string
		current    strings.Builder
	)
	for line := range strings.SplitSeq(script, "\n") {
		trimmed := strings.TrimSpace(line)
		if strings.HasPrefix(trimmed, ".") || strings.HasPrefix(trimmed, "--") {
			continue
		}
		current.WriteString(line)
		current.WriteString("\n")
		if strings.HasSuffix(trimmed, ";") {
			statements = append(statements, strings.TrimSpace(current.String()))
			current.Reset()
		}
	}
	if strings.TrimSpace(current.String()) != "" {
		t.Fatalf("script ends inside a statement: %q", current.String())
	}
	return statements
}

// structureOf returns every stored object definition, the whole structure of the
// file as one comparable value.
func structureOf(t *testing.T, path string) string {
	t.Helper()
	conn, err := sql.Open("sqlite", path)
	if err != nil {
		t.Fatalf("open %s: %v", path, err)
	}
	defer func() { _ = conn.Close() }()
	rows, err := conn.Query("SELECT type, name, coalesce(sql, '') FROM sqlite_master ORDER BY type, name")
	if err != nil {
		t.Fatalf("read sqlite_master: %v", err)
	}
	defer func() { _ = rows.Close() }()
	var out strings.Builder
	for rows.Next() {
		var kind, name, ddl string
		if err := rows.Scan(&kind, &name, &ddl); err != nil {
			t.Fatalf("scan sqlite_master: %v", err)
		}
		fmt.Fprintf(&out, "%s %s\n%s\n", kind, name, ddl)
	}
	if err := rows.Err(); err != nil {
		t.Fatalf("read sqlite_master: %v", err)
	}
	return out.String()
}

// replaceOnce rewrites one fragment of the declared schema. It fails the test
// when the fragment is gone, so a reformatted declaration cannot silently turn
// the case into a no-op.
func replaceOnce(t *testing.T, text, old, replacement string) string {
	t.Helper()
	if !strings.Contains(text, old) {
		t.Fatalf("%q is no longer in the declared schema; update this test", old)
	}
	return strings.Replace(text, old, replacement, 1)
}

// deviceWithRuntimeLast moves device.runtime to the end of the table, the shape
// the file built by the old hand-written script has.
func deviceWithRuntimeLast(t *testing.T) string {
	t.Helper()
	const runtimeLine = "    runtime          TEXT    NOT NULL DEFAULT '',\n"
	text := replaceOnce(t, schema, runtimeLine, "")
	return replaceOnce(t, text,
		"    auto_update      INTEGER\n)",
		"    auto_update      INTEGER,\n    runtime          TEXT    NOT NULL DEFAULT ''\n)")
}

// TestOpenAcceptsTheDeclaredSchema pins the initialization path: a file that does
// not exist is built from the declaration, and the same file passes the check on
// the next start.
func TestOpenAcceptsTheDeclaredSchema(t *testing.T) {
	path := filepath.Join(t.TempDir(), "mesh.db")
	for round := 1; round <= 2; round++ {
		database, err := Open(path)
		if err != nil {
			t.Fatalf("Open() on round %d: %v", round, err)
		}
		if err := database.Close(); err != nil {
			t.Fatalf("Close() error: %v", err)
		}
	}
}

// TestOpenRejectsSchemaDrift pins the startup contract beyond column names: a
// file whose columns are named exactly like db/db.go but whose defaults or
// constraints differ cannot guarantee what the code assumes, so it must not
// start. Nothing is repaired on the way in.
func TestOpenRejectsSchemaDrift(t *testing.T) {
	cases := []struct {
		name string
		edit func(t *testing.T) string
		want string
	}{
		{
			name: "column default changed",
			edit: func(t *testing.T) string {
				return replaceOnce(t, schema, "    name             TEXT    NOT NULL DEFAULT ''", "    name             TEXT    NOT NULL DEFAULT 'x'")
			},
			want: "name",
		},
		{
			name: "column missing",
			edit: func(t *testing.T) string {
				return replaceOnce(t, schema, "    runtime          TEXT    NOT NULL DEFAULT '',\n", "")
			},
			want: "runtime",
		},
		{
			name: "column added",
			edit: func(t *testing.T) string {
				return replaceOnce(t, schema,
					"    position         INTEGER NOT NULL DEFAULT 0,\n    auto_update      INTEGER",
					"    position         INTEGER NOT NULL DEFAULT 0,\n    extra            TEXT    NOT NULL DEFAULT '',\n    auto_update      INTEGER")
			},
			want: "extra",
		},
		{
			name: "check constraint changed",
			edit: func(t *testing.T) string {
				return replaceOnce(t, schema, "CHECK (slot IN ('client', 'launcher'))", "CHECK (slot IN ('client', 'launcher', 'other'))")
			},
			want: "CHECK",
		},
		{
			name: "unique constraint dropped",
			edit: func(t *testing.T) string {
				return replaceOnce(t, schema, "    public_id        TEXT    NOT NULL UNIQUE,", "    public_id        TEXT    NOT NULL,")
			},
			want: "UNIQUE",
		},
		{
			name: "table missing",
			edit: func(t *testing.T) string {
				return replaceOnce(t, schema, `CREATE TABLE device_group (
    id       INTEGER PRIMARY KEY AUTOINCREMENT,
    name     TEXT    NOT NULL DEFAULT '',
    position INTEGER NOT NULL DEFAULT 0
);`, "")
			},
			want: "device_group",
		},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			path := filepath.Join(t.TempDir(), "mesh.db")
			createFileDB(t, path, tc.edit(t))
			if _, err := Open(path); err == nil {
				t.Fatalf("Open() accepted a database with %s", tc.name)
			} else if !strings.Contains(err.Error(), tc.want) {
				t.Fatalf("Open() error %q does not mention %q", err, tc.want)
			}
		})
	}
}

// TestOpenRejectsADifferentDefinitionOfTheSameObjects pins the accepted domain:
// only the text produced by the current declaration passes, so a hand-built file
// with equal meaning (keyword case, spacing, a comment, column order) is refused.
func TestOpenRejectsADifferentDefinitionOfTheSameObjects(t *testing.T) {
	cases := []struct {
		name string
		edit func(t *testing.T) string
		want string
	}{
		{
			name: "keywords and spacing rewritten",
			edit: func(t *testing.T) string {
				text := replaceOnce(t, schema,
					"CHECK (slot IN ('client', 'launcher'))",
					"check( slot in ('client','launcher') )")
				return replaceOnce(t, text,
					"CHECK (slot = 'client' OR (notes = '' AND auto_update = 0))",
					"CHECK ( slot='client' or ( notes='' and auto_update=0 ) )")
			},
			want: "release",
		},
		{
			name: "comment added inside a table",
			edit: func(t *testing.T) string {
				return replaceOnce(t, schema, "CREATE TABLE device (\n", "CREATE TABLE device (\n    -- 这一句只是注释\n")
			},
			want: "device",
		},
		{
			name: "column order changed",
			edit: func(t *testing.T) string {
				return deviceWithRuntimeLast(t)
			},
			want: "device",
		},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			path := filepath.Join(t.TempDir(), "mesh.db")
			createFileDB(t, path, tc.edit(t))
			if _, err := Open(path); err == nil {
				t.Fatalf("Open() accepted a database with %s", tc.name)
			} else if !strings.Contains(err.Error(), tc.want) {
				t.Fatalf("Open() error %q does not mention %q", err, tc.want)
			}
		})
	}
}

// TestOpenRejectsAnIndexThatLostItsConstraint pins the index half: the same name
// and columns are not enough if the uniqueness is gone.
func TestOpenRejectsAnIndexThatLostItsConstraint(t *testing.T) {
	path := filepath.Join(t.TempDir(), "mesh.db")
	current, err := Open(path)
	if err != nil {
		t.Fatalf("Open() on a fresh database: %v", err)
	}
	if err := current.Close(); err != nil {
		t.Fatalf("Close() error: %v", err)
	}

	conn, err := sql.Open("sqlite", path)
	if err != nil {
		t.Fatalf("reopen the file: %v", err)
	}
	if _, err := conn.Exec("DROP INDEX device_pubkey"); err != nil {
		_ = conn.Close()
		t.Fatalf("drop the declared index: %v", err)
	}
	if _, err := conn.Exec("CREATE INDEX device_pubkey ON device (pubkey)"); err != nil {
		_ = conn.Close()
		t.Fatalf("recreate the index without its constraint: %v", err)
	}
	if err := conn.Close(); err != nil {
		t.Fatalf("close the aged file: %v", err)
	}

	if _, err := Open(path); err == nil {
		t.Fatal("Open() accepted an index without its constraint")
	} else if !strings.Contains(err.Error(), "device_pubkey") || !strings.Contains(err.Error(), "UNIQUE") {
		t.Fatalf("Open() error %q does not name the index and UNIQUE", err)
	}
}

// TestOpenRejectsAnExtraUniqueIndex pins what may exist besides the declaration:
// a UNIQUE index changes which rows the table will store, so it is a structural
// difference, while a plain index only accelerates a query and is allowed.
func TestOpenRejectsAnExtraUniqueIndex(t *testing.T) {
	aged := func(t *testing.T, statement string) error {
		t.Helper()
		path := filepath.Join(t.TempDir(), "mesh.db")
		current, err := Open(path)
		if err != nil {
			t.Fatalf("Open() on a fresh database: %v", err)
		}
		if err := current.Close(); err != nil {
			t.Fatalf("Close() error: %v", err)
		}
		conn, err := sql.Open("sqlite", path)
		if err != nil {
			t.Fatalf("reopen the file: %v", err)
		}
		if _, err := conn.Exec(statement); err != nil {
			_ = conn.Close()
			t.Fatalf("apply %q: %v", statement, err)
		}
		if err := conn.Close(); err != nil {
			t.Fatalf("close the aged file: %v", err)
		}
		database, err := Open(path)
		if database != nil {
			if closeErr := database.Close(); closeErr != nil {
				t.Fatalf("Close() error: %v", closeErr)
			}
		}
		return err
	}

	err := aged(t, "CREATE UNIQUE INDEX device_name_unique ON device (name)")
	if err == nil {
		t.Fatal("Open() accepted an added UNIQUE index")
	}
	if !strings.Contains(err.Error(), "device_name_unique") || !strings.Contains(err.Error(), "unique index") {
		t.Fatalf("Open() error %q does not name the added unique index", err)
	}

	if err := aged(t, "CREATE INDEX device_name_lookup ON device (name)"); err != nil {
		t.Fatalf("Open() rejected a plain added index: %v", err)
	}
}

// TestOpenAllowsTheProbeTable pins the one declared exception: /readyz writes
// __probe, and a file that holds it still passes the next start.
func TestOpenAllowsTheProbeTable(t *testing.T) {
	path := filepath.Join(t.TempDir(), "mesh.db")
	current, err := Open(path)
	if err != nil {
		t.Fatalf("Open() on a fresh database: %v", err)
	}
	if err := current.Probe(context.Background()); err != nil {
		t.Fatalf("Probe() error: %v", err)
	}
	if err := current.Close(); err != nil {
		t.Fatalf("Close() error: %v", err)
	}
	database, err := Open(path)
	if err != nil {
		t.Fatalf("Open() rejected a database with the probe table: %v", err)
	}
	if err := database.Close(); err != nil {
		t.Fatalf("Close() error: %v", err)
	}
}

// TestOpenDoesNotCreateMissingObjects pins the startup semantics: a file missing
// a declared table or index is refused and left exactly as it was, because SQLite
// would otherwise create the missing object before the check runs.
func TestOpenDoesNotCreateMissingObjects(t *testing.T) {
	cases := []struct {
		name   string
		edit   func(t *testing.T) string
		object string
	}{
		{
			name: "table",
			edit: func(t *testing.T) string {
				return replaceOnce(t, schema, `CREATE TABLE device_group (
    id       INTEGER PRIMARY KEY AUTOINCREMENT,
    name     TEXT    NOT NULL DEFAULT '',
    position INTEGER NOT NULL DEFAULT 0
);`, "")
			},
			object: "device_group",
		},
		{
			name: "index",
			edit: func(t *testing.T) string {
				return replaceOnce(t, schema, "CREATE UNIQUE INDEX device_pubkey ON device (pubkey);\n", "")
			},
			object: "device_pubkey",
		},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			path := filepath.Join(t.TempDir(), "mesh.db")
			createFileDB(t, path, tc.edit(t))
			if _, err := Open(path); err == nil {
				t.Fatalf("Open() accepted a database without %s", tc.object)
			} else if !strings.Contains(err.Error(), tc.object) {
				t.Fatalf("Open() error %q does not name %s", err, tc.object)
			}
			conn, err := sql.Open("sqlite", path)
			if err != nil {
				t.Fatalf("reopen the file: %v", err)
			}
			defer func() { _ = conn.Close() }()
			var count int
			if err := conn.QueryRow("SELECT count(*) FROM sqlite_master WHERE name = ?", tc.object).Scan(&count); err != nil {
				t.Fatalf("read sqlite_master: %v", err)
			}
			if count != 0 {
				t.Fatalf("Open() created %s in a database that lacked it", tc.object)
			}
		})
	}
}

// TestRebuildSQLRewritesTheDeclaration pins the generation path behind
// build/rebuild-device-release.sql: a file whose device table has the old shape
// (runtime last, no pubkey check) is rebuilt by that script, keeps its rows, and
// passes the check afterwards.
func TestRebuildSQLRewritesTheDeclaration(t *testing.T) {
	ddl := deviceWithRuntimeLast(t)
	ddl = replaceOnce(t, ddl,
		"    pubkey           TEXT    NOT NULL CHECK (pubkey <> ''),",
		"    pubkey           TEXT    NOT NULL,")
	path := filepath.Join(t.TempDir(), "mesh.db")
	createFileDB(t, path, ddl)

	conn, err := sql.Open("sqlite", path)
	if err != nil {
		t.Fatalf("open the aged file: %v", err)
	}
	if _, err := conn.Exec(`INSERT INTO device
		(id, public_id, name, hostname, pubkey, config_toml, config_hash, created_at,
		 last_seen_at, last_ip, last_config_hash, last_app_version, last_platform,
		 runtime, group_id, position, auto_update)
		VALUES (7, 'd_7', 'laptop', 'laptop-host', 'pk-7', 'cfg', 'hash', 100,
		        200, '10.0.0.7', 'reported', '2026.11.30-1', 'windows/amd64',
		        '{"os":"windows"}', 0, 3, 1)`); err != nil {
		_ = conn.Close()
		t.Fatalf("insert the old device row: %v", err)
	}
	if _, err := conn.Exec(`INSERT INTO release
		(id, platform, slot, version, url, sha256, signature, notes, auto_update)
		VALUES (2, 'windows/amd64', 'client', '2026.11.30-1', 'https://example/mesh',
		        'abc', 'sig-2', 'release notes', 1)`); err != nil {
		_ = conn.Close()
		t.Fatalf("insert the old release row: %v", err)
	}
	if err := conn.Close(); err != nil {
		t.Fatalf("close the aged file: %v", err)
	}

	script, err := RebuildSQL([]string{"device", "release"})
	if err != nil {
		t.Fatalf("RebuildSQL() error: %v", err)
	}
	if err := runScript(t, path, script); err != nil {
		t.Fatalf("run the rebuild script: %v", err)
	}

	database, err := Open(path)
	if err != nil {
		t.Fatalf("Open() after the rebuild: %v", err)
	}
	defer func() { _ = database.Close() }()
	var (
		name, runtime string
		autoUpdate    int
	)
	if err := database.conn.QueryRow("SELECT name, runtime, auto_update FROM device WHERE id = 7").Scan(&name, &runtime, &autoUpdate); err != nil {
		t.Fatalf("read the rebuilt device row: %v", err)
	}
	if name != "laptop" || runtime != `{"os":"windows"}` || autoUpdate != 1 {
		t.Fatalf("rebuilt device row = %q, %q, %d", name, runtime, autoUpdate)
	}
	var signature string
	if err := database.conn.QueryRow("SELECT signature FROM release WHERE platform = 'windows/amd64' AND slot = 'client'").Scan(&signature); err != nil {
		t.Fatalf("read the rebuilt release row: %v", err)
	}
	if signature != "sig-2" {
		t.Fatalf("rebuilt release signature = %q", signature)
	}
}

// TestRebuildScriptKeepsTheFileWhenARowIsRefused pins the failure half of the
// rebuild promise: 一行旧值不满足新约束时脚本停在复制那一步，库里的结构与全部行
// 都保持原样——重建不是「尽量改」。
func TestRebuildScriptKeepsTheFileWhenARowIsRefused(t *testing.T) {
	// 旧 device 表没有 pubkey 的 CHECK，因此能存下空公钥；新声明不接受这种行。
	ddl := replaceOnce(t, schema,
		"    pubkey           TEXT    NOT NULL CHECK (pubkey <> ''),",
		"    pubkey           TEXT    NOT NULL,")
	path := filepath.Join(t.TempDir(), "mesh.db")
	createFileDB(t, path, ddl)
	conn, err := sql.Open("sqlite", path)
	if err != nil {
		t.Fatalf("open the aged file: %v", err)
	}
	if _, err := conn.Exec("INSERT INTO device (id, public_id, pubkey, created_at) VALUES (3, 'd_3', '', 100)"); err != nil {
		_ = conn.Close()
		t.Fatalf("insert the row the new declaration refuses: %v", err)
	}
	if err := conn.Close(); err != nil {
		t.Fatalf("close the aged file: %v", err)
	}
	before := structureOf(t, path)

	script, err := RebuildSQL([]string{"device"})
	if err != nil {
		t.Fatalf("RebuildSQL() error: %v", err)
	}
	if err := runScript(t, path, script); err == nil {
		t.Fatal("the rebuild accepted a row the declaration refuses")
	}
	if after := structureOf(t, path); after != before {
		t.Fatalf("the failed rebuild changed the structure:\n%s\nwant\n%s", after, before)
	}
	conn, err = sql.Open("sqlite", path)
	if err != nil {
		t.Fatalf("reopen the file: %v", err)
	}
	defer func() { _ = conn.Close() }()
	var count int
	if err := conn.QueryRow("SELECT count(*) FROM device WHERE id = 3 AND pubkey = ''").Scan(&count); err != nil {
		t.Fatalf("read the refused row: %v", err)
	}
	if count != 1 {
		t.Fatalf("the refused row is gone: %d rows, want the original one", count)
	}
}

// TestRebuildScriptVerifiesTheStoredDefinition pins the last step: 脚本自己比对库里
// 存的定义与声明，对不上就不提交——重建的成功判据不依赖运维事后跑一次 Open。
func TestRebuildScriptVerifiesTheStoredDefinition(t *testing.T) {
	path := filepath.Join(t.TempDir(), "mesh.db")
	createFileDB(t, path, schema)
	before := structureOf(t, path)
	script, err := RebuildSQL([]string{"device"})
	if err != nil {
		t.Fatalf("RebuildSQL() error: %v", err)
	}
	// 只改真正的 CREATE 语句：校验用的那份原文里同一行之后跟着双写过的引号，
	// 因此不会被同一处替换命中。复制与索引都会成功，只有末尾的校验能发现差异。
	tampered := strings.Replace(script, "CREATE TABLE device (\n",
		"CREATE TABLE device (\n    extra_col        TEXT    NOT NULL DEFAULT '',\n", 1)
	if tampered == script {
		t.Fatal("the declared device statement is no longer in the script")
	}
	if err := runScript(t, path, tampered); err == nil {
		t.Fatal("a rebuild that stored another structure than the declaration reported success")
	}
	if after := structureOf(t, path); after != before {
		t.Fatalf("the failed rebuild changed the structure:\n%s\nwant\n%s", after, before)
	}
}

// TestRebuildAcceptsTheOldCredentialStates pins the deployment step of the third
// state: 旧声明只允许 pending 与 issued，重建之后新声明接受 revoking，已有行与数据
// 原样保留，不必重新签发任何凭据。
func TestRebuildAcceptsTheOldCredentialStates(t *testing.T) {
	old := replaceOnce(t, schema,
		"CHECK (state IN ('pending', 'issued', 'revoking'))",
		"CHECK (state IN ('pending', 'issued'))")
	path := filepath.Join(t.TempDir(), "mesh.db")
	createFileDB(t, path, old)
	conn, err := sql.Open("sqlite", path)
	if err != nil {
		t.Fatalf("open the aged file: %v", err)
	}
	for _, row := range []struct{ id, state string }{{"c-pending", "pending"}, {"c-issued", "issued"}} {
		if _, err := conn.Exec("INSERT INTO credential (credential_id, device_public_id, state, expires_at, created_at) VALUES (?, 'd_1', ?, 700, 100)",
			row.id, row.state); err != nil {
			_ = conn.Close()
			t.Fatalf("insert the %s row: %v", row.state, err)
		}
	}
	if err := conn.Close(); err != nil {
		t.Fatalf("close the aged file: %v", err)
	}

	script, err := RebuildSQL([]string{"credential"})
	if err != nil {
		t.Fatalf("RebuildSQL() error: %v", err)
	}
	if err := runScript(t, path, script); err != nil {
		t.Fatalf("run the rebuild script: %v", err)
	}

	database, err := Open(path)
	if err != nil {
		t.Fatalf("Open() after the rebuild: %v", err)
	}
	defer func() { _ = database.Close() }()
	rows, err := database.ListCredentials("d_1")
	if err != nil {
		t.Fatalf("ListCredentials() error: %v", err)
	}
	if len(rows) != 2 {
		t.Fatalf("rows after the rebuild = %+v, want both kept", rows)
	}
	// 新状态在新声明下可写：部署之后撤销意图才落得下去。
	if err := database.MarkCredentialRevoking("d_1", "c-issued"); err != nil {
		t.Fatalf("MarkCredentialRevoking() after the rebuild: %v", err)
	}
}

// TestFailedInitializationLeavesNothingBehind pins the atomic half of startup: 新库
// 建到一半失败时不留下任何对象，下一次启动仍然按空库初始化，而不是面对一套不完整
// 的结构被核对永远拒绝。
func TestFailedInitializationLeavesNothingBehind(t *testing.T) {
	path := filepath.Join(t.TempDir(), "mesh.db")
	conn, err := sql.Open("sqlite", path)
	if err != nil {
		t.Fatalf("open %s: %v", path, err)
	}
	conn.SetMaxOpenConns(1)
	// 第一条语句是好的，第二条是坏的。
	const broken = "CREATE TABLE first (a TEXT NOT NULL);\nCREATE TABLE second (a TEXT NOT NULL CHECK (a IN (oops)));\n"
	if err := createSchema(conn, broken); err == nil {
		_ = conn.Close()
		t.Fatal("createSchema() accepted a broken declaration")
	}
	var count int
	if err := conn.QueryRow("SELECT count(*) FROM sqlite_master").Scan(&count); err != nil {
		_ = conn.Close()
		t.Fatalf("read sqlite_master: %v", err)
	}
	if err := conn.Close(); err != nil {
		t.Fatalf("close the file: %v", err)
	}
	if count != 0 {
		t.Fatalf("a failed initialization left %d objects behind", count)
	}
	database, err := Open(path)
	if err != nil {
		t.Fatalf("Open() after a failed initialization: %v", err)
	}
	if err := database.Close(); err != nil {
		t.Fatalf("Close() error: %v", err)
	}
}

// TestProbeDefinitionMatchesItsCreateStatement pins the two probe texts apart:
// SQLite drops IF NOT EXISTS from the definition it stores, so the comparison
// text and the create text differ by exactly those words — and the probe table
// /readyz writes stores the comparison text.
func TestProbeDefinitionMatchesItsCreateStatement(t *testing.T) {
	if got := strings.Replace(probeCreate, "CREATE TABLE IF NOT EXISTS "+probeTable, "CREATE TABLE "+probeTable, 1); got != probeDecl {
		t.Fatalf("probeCreate without IF NOT EXISTS = %q, want %q", got, probeDecl)
	}
	d := openTemp(t)
	if err := d.Probe(t.Context()); err != nil {
		t.Fatalf("Probe() error: %v", err)
	}
	var stored string
	if err := d.conn.QueryRow("SELECT sql FROM sqlite_master WHERE type = 'table' AND name = ?", probeTable).Scan(&stored); err != nil {
		t.Fatalf("read the stored probe definition: %v", err)
	}
	if stored != probeDecl {
		t.Fatalf("stored probe definition = %q, want %q", stored, probeDecl)
	}
}

// TestOpenRejectsAProbeTableWithAnotherDefinition pins that the probe exception is
// only a name: 探针表不在声明里，但它的定义必须就是运行时写入的那一份，否则
// 模式核对通过而探针写入落在另一套约束上。
func TestOpenRejectsAProbeTableWithAnotherDefinition(t *testing.T) {
	path := filepath.Join(t.TempDir(), "mesh.db")
	current, err := Open(path)
	if err != nil {
		t.Fatalf("Open() on a fresh database: %v", err)
	}
	if err := current.Close(); err != nil {
		t.Fatalf("Close() error: %v", err)
	}
	conn, err := sql.Open("sqlite", path)
	if err != nil {
		t.Fatalf("reopen the file: %v", err)
	}
	if _, err := conn.Exec("CREATE TABLE " + probeTable + " (id INTEGER PRIMARY KEY, at TEXT NOT NULL)"); err != nil {
		_ = conn.Close()
		t.Fatalf("write another probe table: %v", err)
	}
	if err := conn.Close(); err != nil {
		t.Fatalf("close the file: %v", err)
	}
	if _, err := Open(path); err == nil {
		t.Fatal("Open() accepted a probe table with another definition")
	} else if !strings.Contains(err.Error(), probeTable) {
		t.Fatalf("Open() error %q does not name %s", err, probeTable)
	}
}

// TestOpenRejectsATableThatOnlyLooksInternal pins the internal-object filter:
// SQLite keeps its own objects under the literal prefix sqlite_, so a user table
// whose name merely starts the same way is an ordinary undeclared object and must
// not slip past the comparison through the wildcard underscore of LIKE.
func TestOpenRejectsATableThatOnlyLooksInternal(t *testing.T) {
	path := filepath.Join(t.TempDir(), "mesh.db")
	current, err := Open(path)
	if err != nil {
		t.Fatalf("Open() on a fresh database: %v", err)
	}
	if err := current.Close(); err != nil {
		t.Fatalf("Close() error: %v", err)
	}
	conn, err := sql.Open("sqlite", path)
	if err != nil {
		t.Fatalf("reopen the file: %v", err)
	}
	if _, err := conn.Exec("CREATE TABLE sqliteExtra (id INTEGER PRIMARY KEY)"); err != nil {
		_ = conn.Close()
		t.Fatalf("write the look-alike table: %v", err)
	}
	if err := conn.Close(); err != nil {
		t.Fatalf("close the file: %v", err)
	}
	if _, err := Open(path); err == nil {
		t.Fatal("Open() accepted an undeclared table whose name looks internal")
	} else if !strings.Contains(err.Error(), "sqliteExtra") {
		t.Fatalf("Open() error %q does not name the undeclared table", err)
	}
}
