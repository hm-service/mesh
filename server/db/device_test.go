package db

import (
	"context"
	"database/sql"
	"errors"
	"fmt"
	"path/filepath"
	"strings"
	"testing"
)

func openTemp(t *testing.T) *DB {
	t.Helper()
	d, err := Open(filepath.Join(t.TempDir(), "mesh.db"))
	if err != nil {
		t.Fatalf("Open() error: %v", err)
	}
	t.Cleanup(func() { _ = d.Close() })
	return d
}

func TestDeviceRoundTrip(t *testing.T) {
	d := openTemp(t)
	want := Device{
		PublicID:   "d_1",
		Name:       "laptop",
		Hostname:   "DESKTOP",
		Pubkey:     "pk",
		ConfigTOML: "a = 1\n",
		ConfigHash: "abc",
		CreatedAt:  7,
		LastIP:     "10.0.0.1",
	}
	if err := d.Create(want, 10); err != nil {
		t.Fatalf("Create() error: %v", err)
	}
	got, err := d.Get("d_1")
	if err != nil {
		t.Fatalf("Get() error: %v", err)
	}
	if got != want {
		t.Fatalf("device = %+v, want %+v", got, want)
	}
	// 公钥是槽位的身份：心跳只凭它找到行。
	if byPubkey, err := d.GetByPubkey("pk"); err != nil || byPubkey.PublicID != "d_1" {
		t.Fatalf("GetByPubkey() = %+v, %v", byPubkey, err)
	}
	if _, err := d.GetByPubkey("another"); !errors.Is(err, ErrNotFound) {
		t.Fatalf("GetByPubkey(unknown) = %v, want ErrNotFound", err)
	}
	// 空公钥不可能是任何一行的身份。
	if _, err := d.GetByPubkey(""); !errors.Is(err, ErrNotFound) {
		t.Fatalf("GetByPubkey(\"\") = %v, want ErrNotFound", err)
	}
}

// TestObserveMatchesTheAuthenticatedKey pins the condition of the observation
// write: the row is only touched while it still holds the key the request
// authenticated as. A slot rebound to another key is another identity, so the
// previous key's write must match no row.
func TestObserveMatchesTheAuthenticatedKey(t *testing.T) {
	d := openTemp(t)
	if err := d.Create(Device{PublicID: "d_1", Pubkey: "pk1"}, 10); err != nil {
		t.Fatal(err)
	}
	now := int64(1_800_000_000)
	got, err := d.Observe("d_1", "pk1", Observation{Hostname: "HOST-1", ConfigHash: "h1", AppVersion: "v1", IP: "10.0.0.9"}, now)
	if err != nil {
		t.Fatalf("Observe() error: %v", err)
	}
	if got.Hostname != "HOST-1" || got.LastConfigHash != "h1" || got.LastAppVersion != "v1" || got.LastIP != "10.0.0.9" || got.LastSeenAt != now {
		t.Fatalf("observed row = %+v, want the reported observations", got)
	}
	// 空 hostname 与空 IP 不覆盖已存的值：心跳可以只报自己变了的那些字段。
	kept, err := d.Observe("d_1", "pk1", Observation{ConfigHash: "h2"}, now+1)
	if err != nil {
		t.Fatalf("Observe() with an empty hostname: %v", err)
	}
	if kept.Hostname != "HOST-1" || kept.LastIP != "10.0.0.9" || kept.LastConfigHash != "h2" {
		t.Fatalf("empty observations overwrote stored ones: %+v", kept)
	}

	// 槽位换了一把钥匙：旧身份写下的观测值不再属于它。
	if _, err := d.Rebind("d_1", "pk2"); err != nil {
		t.Fatal(err)
	}
	before, err := d.Get("d_1")
	if err != nil {
		t.Fatal(err)
	}
	if _, err := d.Observe("d_1", "pk1", Observation{ConfigHash: "h3", AppVersion: "v3"}, now+2); !errors.Is(err, ErrIdentityChanged) {
		t.Fatalf("Observe() with the previous key = %v, want ErrIdentityChanged", err)
	}
	after, err := d.Get("d_1")
	if err != nil {
		t.Fatal(err)
	}
	if after != before {
		t.Fatalf("the refused observation wrote the row: %+v -> %+v", before, after)
	}
	if _, err := d.Observe("d_missing", "pk1", Observation{}, now+2); !errors.Is(err, ErrNotFound) {
		t.Fatalf("Observe() on a missing slot = %v, want ErrNotFound", err)
	}
	if _, err := d.Observe("d_1", "pk2", Observation{ConfigHash: "h2"}, now+3); err != nil {
		t.Fatalf("Observe() with the current key: %v", err)
	}
}

func TestDeviceLimit(t *testing.T) {
	d := openTemp(t)
	for i := range 3 {
		id := fmt.Sprintf("d_%d", i)
		if err := d.Create(Device{PublicID: id, Pubkey: "pk_" + id}, 3); err != nil {
			t.Fatalf("Create(%d) error: %v", i, err)
		}
	}
	if err := d.Create(Device{PublicID: "d_extra", Pubkey: "pk_extra"}, 3); !errors.Is(err, ErrLimit) {
		t.Fatalf("Create() over limit = %v, want ErrLimit", err)
	}
}

// TestUpdateConfigTouchesOnlyItsColumns pins the field range of the management
// edit: name, configuration text, digest and the device-level auto-update
// override. Identity, observations and creation time are not its columns.
func TestUpdateConfigTouchesOnlyItsColumns(t *testing.T) {
	d := openTemp(t)
	if err := d.Create(Device{
		PublicID:       "d_1",
		Name:           "old",
		Hostname:       "HOST",
		Pubkey:         "pk1",
		ConfigTOML:     "a = 1",
		ConfigHash:     "h1",
		CreatedAt:      7,
		LastSeenAt:     9,
		LastIP:         "10.0.0.1",
		LastConfigHash: "h1",
		LastAppVersion: "v1",
		LastPlatform:   "windows/amd64",
		Runtime:        `{"core":"up"}`,
	}, 10); err != nil {
		t.Fatal(err)
	}
	before, err := d.Get("d_1")
	if err != nil {
		t.Fatal(err)
	}

	forced := true
	updated, err := d.UpdateConfig("d_1", DeviceConfig{
		Name:       "new",
		ConfigTOML: "a = 2",
		ConfigHash: "h2",
		AutoUpdate: AutoUpdateChoice{Set: true, Value: &forced},
	})
	if err != nil {
		t.Fatalf("UpdateConfig() error: %v", err)
	}
	if updated.Name != "new" || updated.ConfigTOML != "a = 2" || updated.ConfigHash != "h2" ||
		updated.AutoUpdate == nil || !*updated.AutoUpdate {
		t.Fatalf("updated = %+v, want the new name, configuration and override", updated)
	}
	if updated.Pubkey != before.Pubkey || updated.Hostname != before.Hostname ||
		updated.CreatedAt != before.CreatedAt || updated.LastSeenAt != before.LastSeenAt ||
		updated.LastIP != before.LastIP || updated.LastConfigHash != before.LastConfigHash ||
		updated.LastAppVersion != before.LastAppVersion || updated.LastPlatform != before.LastPlatform ||
		updated.Runtime != before.Runtime || updated.GroupID != before.GroupID || updated.Position != before.Position {
		t.Fatalf("the update touched columns it does not own: %+v -> %+v", before, updated)
	}
	stored, err := d.Get("d_1")
	if err != nil {
		t.Fatal(err)
	}
	if stored.Name != updated.Name || stored.ConfigTOML != updated.ConfigTOML || stored.ConfigHash != updated.ConfigHash ||
		stored.AutoUpdate == nil || !*stored.AutoUpdate {
		t.Fatalf("stored row = %+v, want the updated snapshot %+v", stored, updated)
	}

	// 请求里没带自动更新字段：这一列保持原样。
	kept, err := d.UpdateConfig("d_1", DeviceConfig{Name: "new", ConfigTOML: "a = 2", ConfigHash: "h2"})
	if err != nil || kept.AutoUpdate == nil || !*kept.AutoUpdate {
		t.Fatalf("update without the override = %+v (%v), want the override kept", kept.AutoUpdate, err)
	}
	// 写回同样的值也是「行存在」。
	if _, err := d.UpdateConfig("d_1", DeviceConfig{Name: "new", ConfigTOML: "a = 2", ConfigHash: "h2"}); err != nil {
		t.Fatalf("UpdateConfig() rewriting the same values: %v", err)
	}

	if _, err := d.UpdateConfig("d_missing", DeviceConfig{Name: "name"}); !errors.Is(err, ErrNotFound) {
		t.Fatalf("UpdateConfig(unknown) = %v, want ErrNotFound", err)
	}
}

// TestRebindClearsPreviousObservations pins the field range of the rebind: the
// identity and the observations of the previous key change; everything the slot
// owns stays.
func TestRebindClearsPreviousObservations(t *testing.T) {
	d := openTemp(t)
	if err := d.Create(Device{
		PublicID:       "d_1",
		Name:           "laptop",
		Hostname:       "HOST",
		Pubkey:         "pk1",
		ConfigTOML:     "a = 1",
		ConfigHash:     "h1",
		CreatedAt:      7,
		LastSeenAt:     9,
		LastIP:         "10.0.0.1",
		LastConfigHash: "h1",
		LastAppVersion: "v1",
		LastPlatform:   "linux/amd64",
		Runtime:        `{"core":"up"}`,
	}, 10); err != nil {
		t.Fatal(err)
	}
	before, err := d.Get("d_1")
	if err != nil {
		t.Fatal(err)
	}
	rebound, err := d.Rebind("d_1", "pk2")
	if err != nil {
		t.Fatalf("Rebind() error: %v", err)
	}
	if rebound.Pubkey != "pk2" {
		t.Fatalf("pubkey = %q, want the new key", rebound.Pubkey)
	}
	if rebound.Hostname != "" || rebound.LastSeenAt != 0 || rebound.LastIP != "" ||
		rebound.LastConfigHash != "" || rebound.LastAppVersion != "" || rebound.LastPlatform != "" || rebound.Runtime != "" {
		t.Fatalf("observations of the previous key survived the rebind: %+v", rebound)
	}
	if rebound.Name != before.Name || rebound.ConfigTOML != before.ConfigTOML ||
		rebound.ConfigHash != before.ConfigHash || rebound.CreatedAt != before.CreatedAt ||
		rebound.GroupID != before.GroupID || rebound.Position != before.Position {
		t.Fatalf("the rebind touched columns it does not own: %+v -> %+v", before, rebound)
	}
	stored, err := d.Get("d_1")
	if err != nil {
		t.Fatal(err)
	}
	if stored != rebound {
		t.Fatalf("stored row = %+v, want the returned snapshot %+v", stored, rebound)
	}
	// 旧钥匙不再指向这个槽位，新钥匙可以。
	if _, err := d.GetByPubkey("pk1"); !errors.Is(err, ErrNotFound) {
		t.Fatalf("the previous key still names a slot: %v", err)
	}
	if byKey, err := d.GetByPubkey("pk2"); err != nil || byKey.PublicID != "d_1" {
		t.Fatalf("GetByPubkey(new key) = %+v, %v", byKey, err)
	}

	// 目标钥匙被别的槽位占着：不写。
	if err := d.Create(Device{PublicID: "d_2", Pubkey: "pk3"}, 10); err != nil {
		t.Fatal(err)
	}
	if _, err := d.Rebind("d_1", "pk3"); !errors.Is(err, ErrPubkeyTaken) {
		t.Fatalf("Rebind() to a taken key = %v, want ErrPubkeyTaken", err)
	}
	if _, err := d.Rebind("d_missing", "pk9"); !errors.Is(err, ErrNotFound) {
		t.Fatalf("Rebind(unknown) = %v, want ErrNotFound", err)
	}
	// 保留自己的钥匙不是冲突。
	if _, err := d.Rebind("d_1", "pk2"); err != nil {
		t.Fatalf("Rebind() keeping the slot's own key: %v", err)
	}
}

func TestDelete(t *testing.T) {
	d := openTemp(t)
	if err := d.Create(Device{PublicID: "d_1", Pubkey: "pk1"}, 10); err != nil {
		t.Fatal(err)
	}
	if _, err := d.Delete("d_1"); err != nil {
		t.Fatalf("Delete() error: %v", err)
	}
	if _, err := d.Get("d_1"); !errors.Is(err, ErrNotFound) {
		t.Fatalf("Get() after delete = %v, want ErrNotFound", err)
	}
	if _, err := d.Delete("d_missing"); !errors.Is(err, ErrNotFound) {
		t.Fatalf("Delete(unknown) = %v, want ErrNotFound", err)
	}
}

// TestPubkeyBelongsToOneSlot pins the identity rule of the device table: two
// slots cannot claim the same key, whether the duplicate arrives through Create
// or through Rebind, and a slot without a key is not a slot. The unique index and
// the CHECK back the rule up; the check exists so the caller gets ErrPubkeyTaken
// instead of a constraint error.
func TestPubkeyBelongsToOneSlot(t *testing.T) {
	d := openTemp(t)
	if err := d.Create(Device{PublicID: "d_1", Pubkey: "pk1"}, 10); err != nil {
		t.Fatalf("Create() error: %v", err)
	}
	if err := d.Create(Device{PublicID: "d_2", Pubkey: "pk1"}, 10); !errors.Is(err, ErrPubkeyTaken) {
		t.Fatalf("Create() with a key another slot holds = %v, want ErrPubkeyTaken", err)
	}
	if _, err := d.Get("d_2"); !errors.Is(err, ErrNotFound) {
		t.Fatalf("the refused create wrote a row: %v", err)
	}

	if err := d.Create(Device{PublicID: "d_2", Pubkey: "pk2"}, 10); err != nil {
		t.Fatalf("Create() error: %v", err)
	}
	if _, err := d.Rebind("d_2", "pk1"); !errors.Is(err, ErrPubkeyTaken) {
		t.Fatalf("Rebind() to a key another slot holds = %v, want ErrPubkeyTaken", err)
	}
	untouched, err := d.Get("d_2")
	if err != nil || untouched.Pubkey != "pk2" {
		t.Fatalf("the refused rebind wrote the row: %+v, %v", untouched, err)
	}

	// 同一个槽位保留自己的钥匙不是冲突。
	if _, err := d.Rebind("d_1", "pk1"); err != nil {
		t.Fatalf("Rebind() keeping the slot's own key: %v", err)
	}

	// 空公钥不是一种身份：表上的 CHECK 拒绝它，库里不会留下没有钥匙的槽位。
	if err := d.Create(Device{PublicID: "d_3"}, 10); err == nil {
		t.Fatal("Create() without a key was accepted")
	}
}

// TestOpenRejectsDatabaseMissingAColumn pins the startup contract: Open compares
// the file with db/db.go and fails with the column named. It does not add the
// column, so a server started against an unmigrated file stops instead of
// running on a silently patched schema.
func TestOpenRejectsDatabaseMissingAColumn(t *testing.T) {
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
		t.Fatalf("open the file to age it: %v", err)
	}
	if _, err := conn.Exec("ALTER TABLE device DROP COLUMN last_platform"); err != nil {
		_ = conn.Close()
		t.Fatalf("prepare a database without device.last_platform: %v", err)
	}
	if err := conn.Close(); err != nil {
		t.Fatalf("close the aged file: %v", err)
	}

	if _, err := Open(path); err == nil {
		t.Fatal("Open() accepted a database without device.last_platform")
	} else if !strings.Contains(err.Error(), "last_platform") {
		t.Fatalf("Open() error %q does not name the missing column", err)
	}

	// The failed start left the old table alone: nothing was added back.
	conn, err = sql.Open("sqlite", path)
	if err != nil {
		t.Fatalf("reopen the file: %v", err)
	}
	defer func() { _ = conn.Close() }()
	columns, err := tableColumnNames(conn, "device")
	if err != nil {
		t.Fatalf("inspect device columns: %v", err)
	}
	for _, column := range columns {
		if column == "last_platform" {
			t.Fatal("Open() added last_platform to a database that lacked it")
		}
	}
}

func TestReleasePerPlatform(t *testing.T) {
	d := openTemp(t)
	if _, found, err := d.Release("windows/amd64"); err != nil || found {
		t.Fatalf("Release() on empty database = found %v, %v", found, err)
	}
	first := ClientSlot{Version: "v1", URL: "u1", SHA256: "s1", Signature: "sig1"}
	if err := d.PublishSlots(t.Context(), "windows/amd64", &first, nil); err != nil {
		t.Fatalf("PublishSlots() error: %v", err)
	}
	second := ClientSlot{Version: "v2", URL: "u2", SHA256: "s2", Signature: "sig2"}
	if err := d.PublishSlots(t.Context(), "windows/amd64", &second, nil); err != nil {
		t.Fatalf("PublishSlots() second error: %v", err)
	}
	got, found, err := d.Release("windows/amd64")
	if err != nil || !found || got.Client == nil || got.Launcher != nil ||
		*got.Client != second {
		t.Fatalf("Release() = %+v, found %v, %v; want the second client slot", got, found, err)
	}
	if err := d.PublishSlots(t.Context(), "linux/amd64", &ClientSlot{Version: "v9", Signature: "sig9"}, nil); err != nil {
		t.Fatalf("PublishSlots() linux error: %v", err)
	}
	all, err := d.Releases()
	if err != nil || len(all) != 2 {
		t.Fatalf("Releases() = %+v, %v; want 2 rows", all, err)
	}
	if err := d.DeleteRelease("linux/amd64"); err != nil {
		t.Fatalf("DeleteRelease() error: %v", err)
	}
	if _, found, _ := d.Release("linux/amd64"); found {
		t.Fatal("linux release survived DeleteRelease")
	}
}

// TestReleaseSlotsAreIndependent pins the storage contract behind the two
// published artifacts: the client package and the launcher are separate rows,
// so each has its own write and delete path and one never disturbs the other.
func TestReleaseSlotsAreIndependent(t *testing.T) {
	d := openTemp(t)
	client := ClientSlot{Version: "v1", URL: "u1", SHA256: "s1", Signature: "sig1", Notes: "n1", AutoUpdate: true}
	if err := d.PublishSlots(t.Context(), "windows/amd64", &client, nil); err != nil {
		t.Fatalf("PublishSlots() client error: %v", err)
	}
	launcher := LauncherSlot{Version: "l1", URL: "lu1", SHA256: "ls1", Signature: "lsig1"}
	if err := d.PublishSlots(t.Context(), "windows/amd64", nil, &launcher); err != nil {
		t.Fatalf("PublishSlots() launcher error: %v", err)
	}
	// Publishing the launcher leaves the package's switch where the admin put it.
	got, found, err := d.Release("windows/amd64")
	if err != nil || !found || got.Client == nil || got.Launcher == nil {
		t.Fatalf("Release() = %+v, found %v, %v; want both slots", got, found, err)
	}
	if *got.Client != client || *got.Launcher != launcher {
		t.Fatalf("Release() = %+v, want %+v and %+v", got, client, launcher)
	}

	// Clearing the launcher leaves the client package alone.
	if err := d.ClearLauncher("windows/amd64"); err != nil {
		t.Fatalf("ClearLauncher() error: %v", err)
	}
	got, found, err = d.Release("windows/amd64")
	if err != nil || !found || got.Launcher != nil || got.Client == nil || *got.Client != client {
		t.Fatalf("after ClearLauncher() = %+v, found %v, %v; want only the client slot", got, found, err)
	}

	// A launcher-only platform disappears once its row is cleared.
	if err := d.PublishSlots(t.Context(), "linux/amd64", nil, &LauncherSlot{Version: "l9", URL: "lu9", SHA256: "ls9", Signature: "lsig9"}); err != nil {
		t.Fatalf("PublishSlots() launcher-only error: %v", err)
	}
	if err := d.ClearLauncher("linux/amd64"); err != nil {
		t.Fatalf("ClearLauncher() error: %v", err)
	}
	if _, found, err := d.Release("linux/amd64"); err != nil || found {
		t.Fatalf("launcher row left behind: found %v, %v", found, err)
	}
}

// TestPublishSlotsIsAtomic pins that the two slots of one publish land together:
// the writes share a transaction, so the second row can never exist alone.
func TestPublishSlotsIsAtomic(t *testing.T) {
	d := openTemp(t)
	if err := d.PublishSlots(t.Context(), "windows/amd64",
		&ClientSlot{Version: "v1", URL: "u1", SHA256: "s1", Signature: "sig1"},
		&LauncherSlot{Version: "l1", URL: "lu1", SHA256: "ls1", Signature: "lsig1"}); err != nil {
		t.Fatalf("PublishSlots() error: %v", err)
	}
	got, found, err := d.Release("windows/amd64")
	if err != nil || !found || got.Client == nil || got.Launcher == nil {
		t.Fatalf("Release() = %+v, found %v, %v; want both slots", got, found, err)
	}
	if got.Client.Version != "v1" || got.Launcher.Version != "l1" || got.Launcher.SHA256 != "ls1" {
		t.Fatalf("release = %+v, want both slots", got)
	}
}

// TestAnUnsignedReleaseIsRefused pins the other new CHECK: the signature is the
// only thing a client or launcher verifies, so a row that cannot carry one is not
// a publish. Both the missing and the empty case stop at the schema.
func TestAnUnsignedReleaseIsRefused(t *testing.T) {
	d := openTemp(t)
	if _, err := d.conn.Exec("INSERT INTO release (platform, slot, version) " +
		"VALUES ('windows/amd64', 'client', 'v1')"); err == nil {
		t.Fatal("a release row without a signature was accepted")
	}
	if _, err := d.conn.Exec("INSERT INTO release (platform, slot, version, signature) " +
		"VALUES ('windows/amd64', 'client', 'v1', '')"); err == nil {
		t.Fatal("a release row with an empty signature was accepted")
	}
}

// TestLauncherRowCannotCarryClientFields pins the table CHECK: notes and the
// auto-update switch belong to the client package row, so the database refuses
// a launcher row that declares them instead of asking every writer to remember.
func TestLauncherRowCannotCarryClientFields(t *testing.T) {
	d := openTemp(t)
	if _, err := d.conn.Exec("INSERT INTO release (platform, slot, version, signature, notes, auto_update) " +
		"VALUES ('windows/amd64', 'client', 'v1', 'sig1', 'n1', 1)"); err != nil {
		t.Fatalf("a client row with notes and auto_update = %v, want it accepted", err)
	}
	for name, statement := range map[string]string{
		"notes":       "INSERT INTO release (platform, slot, version, signature, notes) VALUES ('linux/amd64', 'launcher', 'l1', 'sig1', 'n1')",
		"auto_update": "INSERT INTO release (platform, slot, version, signature, auto_update) VALUES ('linux/amd64', 'launcher', 'l1', 'sig1', 1)",
	} {
		if _, err := d.conn.Exec(statement); err == nil {
			t.Fatalf("a launcher row with %s was accepted", name)
		}
	}
}

// TestPublishSlotsWritesNothingWhenTheCallerIsDone pins the cancellation boundary
// of a publish: 事务的取得与每一条写入都跟着请求 context，取消之后一个槽位都不落。
func TestPublishSlotsWritesNothingWhenTheCallerIsDone(t *testing.T) {
	d := openTemp(t)
	ctx, cancel := context.WithCancel(t.Context())
	cancel()
	err := d.PublishSlots(ctx, "windows/amd64",
		&ClientSlot{Version: "v1", Signature: "sig1"},
		&LauncherSlot{Version: "l1", Signature: "lsig1"})
	if err == nil {
		t.Fatal("PublishSlots() with a cancelled context returned nil")
	}
	if _, found, err := d.Release("windows/amd64"); err != nil || found {
		t.Fatalf("a cancelled publish stored a slot: found %v, %v", found, err)
	}
}
