package app

import (
	"os"
	"path/filepath"
	"runtime"
	"testing"
)

// TestOpenTightensDatabasePermissions pins what /readyz checks: DATA_DIR is
// 0700, and mesh.db plus any WAL sidecar that exists is 0600. SQLite creates
// its files with the process umask, so Open has to tighten the database file
// itself; Probe then refuses a file other users can read.
func TestOpenTightensDatabasePermissions(t *testing.T) {
	if runtime.GOOS == "windows" {
		t.Skip("permission bits are not enforced on Windows")
	}
	dataDir := filepath.Join(t.TempDir(), "data")
	if err := os.Mkdir(dataDir, 0o755); err != nil {
		t.Fatalf("Mkdir() error: %v", err)
	}
	instance, err := Open(dataDir, Options{})
	if err != nil {
		t.Fatalf("Open() error: %v", err)
	}
	t.Cleanup(func() {
		if err := instance.Close(); err != nil {
			t.Logf("Close() error: %v", err)
		}
	})

	if info, err := os.Stat(dataDir); err != nil {
		t.Fatalf("stat data directory: %v", err)
	} else if got := info.Mode().Perm(); got != 0o700 {
		t.Fatalf("data directory permissions are %04o, want 0700", got)
	}
	for _, name := range databaseFiles {
		info, err := os.Stat(filepath.Join(dataDir, name))
		if err != nil {
			if os.IsNotExist(err) {
				continue
			}
			t.Fatalf("stat %s: %v", name, err)
		}
		if got := info.Mode().Perm(); got != 0o600 {
			t.Fatalf("%s permissions are %04o, want 0600", name, got)
		}
	}
	if err := instance.Probe(t.Context()); err != nil {
		t.Fatalf("Probe() error: %v", err)
	}

	// /readyz must fail when the database is world-readable again.
	if err := os.Chmod(filepath.Join(dataDir, databaseName), 0o644); err != nil {
		t.Fatalf("chmod database: %v", err)
	}
	if err := instance.Probe(t.Context()); err == nil {
		t.Fatal("Probe() = nil, want a permissions error for a 0644 database")
	}
}
