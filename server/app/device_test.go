package app

import (
	"context"
	"encoding/base64"
	"errors"
	"fmt"
	"testing"
	"time"

	"mesh-server/core"
	"mesh-server/db"
	"mesh-server/internal/fakecli"
)

func openTemp(t *testing.T) *App {
	t.Helper()
	instance, err := Open(t.TempDir(), Options{})
	if err != nil {
		t.Fatalf("Open() error: %v", err)
	}
	t.Cleanup(func() {
		if err := instance.Close(); err != nil {
			t.Logf("Close() error: %v", err)
		}
	})
	return instance
}

// createTestDevice creates a slot bound to a fresh key pair. 槽位从创建起就认
// 一把钥匙，所以测试里的设备默认都能从带签名的心跳里认证。
func createTestDevice(t *testing.T, a *App, name, toml string) db.Device {
	t.Helper()
	pubkey, _ := testKeypair(t)
	device, err := a.CreateDevice(t.Context(), name, toml, pubkey)
	if err != nil {
		t.Fatalf("CreateDevice() error: %v", err)
	}
	return device
}

// authOf is the authentication subject the API layer hands to the business
// entry: the slot the key names and the key the signature was verified with.
func authOf(device db.Device) DeviceAuth {
	return DeviceAuth{PublicID: device.PublicID, Pubkey: device.Pubkey}
}

// TestCreateDeviceStoresTheSlot pins what creation writes: the key is the slot's
// identity from the start, the configuration is stored verbatim with its digest,
// and the slot stays offline until its first heartbeat.
func TestCreateDeviceStoresTheSlot(t *testing.T) {
	a := openTemp(t)
	const toml = "hostname = \"auto\"\n"
	pubkey, _ := testKeypair(t)
	device, err := a.CreateDevice(t.Context(), "laptop", toml, pubkey)
	if err != nil {
		t.Fatalf("CreateDevice() error: %v", err)
	}
	if device.Pubkey != pubkey {
		t.Fatalf("stored pubkey = %q, want %q", device.Pubkey, pubkey)
	}
	if device.ConfigHash != core.Hash(toml) || device.ConfigTOML != toml {
		t.Fatalf("stored config = %q/%q", device.ConfigTOML, device.ConfigHash)
	}
	if device.Hostname != "" || device.LastSeenAt != 0 {
		t.Fatalf("a new slot already carries an observation: %+v", device)
	}
	// 没有 pending：设备第一次心跳之前就是 offline（last_seen_at = 0）。
	if got := DeviceStatus(device, a.now()); got != "offline" {
		t.Fatalf("status before the first heartbeat = %q, want offline", got)
	}
	if got, found, err := a.DeviceByPubkey(pubkey); err != nil || !found || got.PublicID != device.PublicID {
		t.Fatalf("DeviceByPubkey() = %+v, found %v, %v", got, found, err)
	}
	// 库里没有的公钥不命中任何槽位，形状不对的值同样不命中。
	if _, found, err := a.DeviceByPubkey(device.Pubkey + "A"); err != nil || found {
		t.Fatalf("DeviceByPubkey(unknown) = found %v, %v", found, err)
	}
	if _, found, err := a.DeviceByPubkey("not-base64!"); err != nil || found {
		t.Fatalf("DeviceByPubkey(unusable) = found %v, %v", found, err)
	}

	if _, err := a.CreateDevice(t.Context(), "   ", toml, pubkey); !errors.Is(err, ErrInvalidInput) {
		t.Fatalf("blank name = %v, want ErrInvalidInput", err)
	}
	if _, err := a.CreateDevice(t.Context(), "name", "   ", pubkey); !errors.Is(err, ErrInvalidInput) {
		t.Fatalf("blank config = %v, want ErrInvalidInput", err)
	}
}

// TestCreateDeviceRejectsUnusableKeys pins the creation-time key check: a value
// that is not base64 of a decodable Ed25519 point can never prove a slot, so it
// must not become one.
func TestCreateDeviceRejectsUnusableKeys(t *testing.T) {
	a := openTemp(t)
	const toml = "a = 1\n"
	identity := make([]byte, 32)
	identity[0] = 1 // y = 1：Edwards 单位元，没有 Montgomery 形式。
	cases := map[string]string{
		"empty":     "",
		"not b64":   "not-base64!",
		"too short": base64.StdEncoding.EncodeToString(make([]byte, 31)),
		"identity":  base64.StdEncoding.EncodeToString(identity),
	}
	for name, pubkey := range cases {
		t.Run(name, func(t *testing.T) {
			if _, err := a.CreateDevice(t.Context(), "laptop", toml, pubkey); !errors.Is(err, ErrPublicKeyInvalid) {
				t.Fatalf("CreateDevice() with a %s key = %v, want ErrPublicKeyInvalid", name, err)
			}
		})
	}
}

// TestCreateDeviceRejectsAKeyAnotherSlotHolds pins the slot-per-key rule at the
// app boundary, so the admin API can answer it instead of surfacing a database
// constraint.
func TestCreateDeviceRejectsAKeyAnotherSlotHolds(t *testing.T) {
	a := openTemp(t)
	first := createTestDevice(t, a, "first", "a = 1\n")
	if _, err := a.CreateDevice(t.Context(), "second", "a = 1\n", first.Pubkey); !errors.Is(err, ErrPubkeyTaken) {
		t.Fatalf("CreateDevice() with a key another slot holds = %v, want ErrPubkeyTaken", err)
	}
}

// TestHeartbeatRecordsTheSlotObservations pins what one authenticated heartbeat
// writes: hostname, last_seen_at, last_ip and the reported config/app/platform.
// An empty hostname or address leaves the stored value alone.
func TestHeartbeatRecordsTheSlotObservations(t *testing.T) {
	clock := struct{ now time.Time }{now: time.Unix(1_732_400_000, 0)}
	a, err := Open(t.TempDir(), Options{Now: func() time.Time { return clock.now }})
	if err != nil {
		t.Fatalf("Open() error: %v", err)
	}
	t.Cleanup(func() { _ = a.Close() })
	ctx := context.Background()
	device := createTestDevice(t, a, "laptop", "a = 1\n")
	auth := authOf(device)

	result, err := a.Heartbeat(ctx, auth, HeartbeatObservation{
		Hostname: "DESKTOP", ConfigHash: "hash-1", AppVersion: "v1", Platform: "windows/amd64", IP: "10.0.0.5",
	})
	if err != nil {
		t.Fatalf("Heartbeat() error: %v", err)
	}
	if result.Config == nil || result.Config.Hash != device.ConfigHash {
		t.Fatalf("config delivery = %+v, want the stored assignment", result.Config)
	}
	stored, found, err := a.DeviceByID(device.PublicID)
	if err != nil || !found {
		t.Fatalf("DeviceByID() = found %v, %v", found, err)
	}
	if stored.Hostname != "DESKTOP" || stored.LastIP != "10.0.0.5" || stored.LastSeenAt != clock.now.Unix() {
		t.Fatalf("observation = %+v, want hostname, address and last seen", stored)
	}
	if stored.LastConfigHash != "hash-1" || stored.LastAppVersion != "v1" || stored.LastPlatform != "windows/amd64" {
		t.Fatalf("observed fields = %+v, want the reported ones", stored)
	}
	if got := DeviceStatus(stored, clock.now); got != "online" {
		t.Fatalf("status after a heartbeat = %q, want online", got)
	}

	// 只报配置：hostname 与地址保持原值。
	if _, err := a.Heartbeat(ctx, auth, HeartbeatObservation{ConfigHash: "hash-2"}); err != nil {
		t.Fatalf("Heartbeat() without a hostname: %v", err)
	}
	kept, found, err := a.DeviceByID(device.PublicID)
	if err != nil || !found {
		t.Fatalf("DeviceByID() = found %v, %v", found, err)
	}
	if kept.Hostname != "DESKTOP" || kept.LastIP != "10.0.0.5" || kept.LastConfigHash != "hash-2" {
		t.Fatalf("empty observations overwrote stored ones: %+v", kept)
	}
}

// TestRebindClearsPreviousObservations pins the hand-over at the app boundary: a
// rebind replaces the key and the observations that key reported, in the same
// update. Slot-owned attributes (name, group, configuration) survive.
func TestRebindClearsPreviousObservations(t *testing.T) {
	a := openTemp(t)
	ctx := context.Background()
	device := createTestDevice(t, a, "laptop", "a = 1\n")
	if _, err := a.Heartbeat(ctx, authOf(device), HeartbeatObservation{
		Hostname: "OLD-HOST", ConfigHash: "old-hash", AppVersion: "2026.11.26-1", Platform: "windows/amd64", IP: "10.0.0.1",
	}); err != nil {
		t.Fatalf("Heartbeat() error: %v", err)
	}
	if _, err := a.UpdateDevice(device.PublicID, "renamed", "a = 2\n", AutoUpdateChoice{}); err != nil {
		t.Fatalf("UpdateDevice() error: %v", err)
	}
	group, err := a.CreateGroup("办公")
	if err != nil {
		t.Fatalf("CreateGroup() error: %v", err)
	}
	if err := a.SetDeviceGroup(device.PublicID, group.ID); err != nil {
		t.Fatalf("SetDeviceGroup() error: %v", err)
	}

	next, _ := testKeypair(t)
	bound, err := a.RebindDevice(ctx, device.PublicID, next)
	if err != nil {
		t.Fatalf("RebindDevice() error: %v", err)
	}
	if bound.Hostname != "" || bound.LastConfigHash != "" || bound.LastAppVersion != "" || bound.LastPlatform != "" {
		t.Fatalf("observations of the previous key survived the rebind: %+v", bound)
	}
	if bound.Name != "renamed" || bound.ConfigTOML != "a = 2\n" || bound.ConfigHash != core.Hash("a = 2\n") || bound.GroupID != group.ID {
		t.Fatalf("slot attributes were lost by the rebind: %+v", bound)
	}
	if bound.Pubkey != next {
		t.Fatalf("identity not replaced: %+v", bound)
	}

	// 旧钥匙不再持有槽位：它的观测写入不落地；新钥匙照常写。
	if _, err := a.Heartbeat(ctx, authOf(device), HeartbeatObservation{ConfigHash: "stale-hash"}); !errors.Is(err, ErrIdentityChanged) {
		t.Fatalf("Heartbeat() with the previous key = %v, want ErrIdentityChanged", err)
	}
	if _, err := a.Heartbeat(ctx, DeviceAuth{PublicID: device.PublicID, Pubkey: next}, HeartbeatObservation{
		Hostname: "NEW-HOST", ConfigHash: "new-hash", AppVersion: "2026.11.27-1", Platform: "linux/amd64",
	}); err != nil {
		t.Fatalf("Heartbeat() with the new key: %v", err)
	}
	same, found, err := a.DeviceByID(device.PublicID)
	if err != nil || !found {
		t.Fatalf("DeviceByID() = found %v, %v", found, err)
	}
	if same.Hostname != "NEW-HOST" || same.LastConfigHash != "new-hash" || same.LastPlatform != "linux/amd64" {
		t.Fatalf("observations of the new key not recorded: %+v", same)
	}
}

// TestRebindPointsTheSlotAtAnotherKey pins the key rotation: the old key stops
// being the slot's identity, the observations it reported are cleared, and only
// the new key can authenticate afterwards.
func TestRebindPointsTheSlotAtAnotherKey(t *testing.T) {
	a := openTemp(t)
	ctx := context.Background()
	device := createTestDevice(t, a, "laptop", "a = 1\n")
	if _, err := a.Heartbeat(ctx, authOf(device), HeartbeatObservation{
		Hostname: "HOST", ConfigHash: "old-hash", AppVersion: "2026.11.26-1", Platform: "windows/amd64", IP: "10.0.0.9",
	}); err != nil {
		t.Fatalf("Heartbeat() error: %v", err)
	}

	// 写之前的拒绝：钥匙不能用、钥匙归别的槽位、槽位不存在。
	if _, err := a.RebindDevice(ctx, device.PublicID, "not-base64!"); !errors.Is(err, ErrPublicKeyInvalid) {
		t.Fatalf("RebindDevice() with an unusable key = %v, want ErrPublicKeyInvalid", err)
	}
	other := createTestDevice(t, a, "other", "a = 1\n")
	before, found, err := a.DeviceByID(device.PublicID)
	if err != nil || !found {
		t.Fatalf("DeviceByID() = found %v, %v", found, err)
	}
	if _, err := a.RebindDevice(ctx, device.PublicID, other.Pubkey); !errors.Is(err, ErrPubkeyTaken) {
		t.Fatalf("RebindDevice() to a key another slot holds = %v, want ErrPubkeyTaken", err)
	}
	if after, found, err := a.DeviceByID(device.PublicID); err != nil || !found || after != before {
		t.Fatalf("a rejected rebind wrote the row: %+v, found %v, %v", after, found, err)
	}
	next, _ := testKeypair(t)
	if _, err := a.RebindDevice(ctx, "d_missing", next); !errors.Is(err, ErrNotFound) {
		t.Fatalf("RebindDevice() of a missing slot = %v, want ErrNotFound", err)
	}

	rebound, err := a.RebindDevice(ctx, device.PublicID, next)
	if err != nil {
		t.Fatalf("RebindDevice() error: %v", err)
	}
	if rebound.Pubkey != next || rebound.Hostname != "" ||
		rebound.LastConfigHash != "" || rebound.LastAppVersion != "" || rebound.LastPlatform != "" {
		t.Fatalf("rebound = %+v, want the new key and cleared observations", rebound)
	}
	// 旧钥匙不再是这个槽位的身份。
	if _, err := a.Heartbeat(ctx, authOf(device), HeartbeatObservation{Hostname: "HOST"}); !errors.Is(err, ErrIdentityChanged) {
		t.Fatalf("Heartbeat() with the replaced key = %v, want ErrIdentityChanged", err)
	}
	// 新钥匙认证并写观测。
	if _, err := a.Heartbeat(ctx, DeviceAuth{PublicID: device.PublicID, Pubkey: next}, HeartbeatObservation{Hostname: "HOST"}); err != nil {
		t.Fatalf("Heartbeat() with the new key: %v", err)
	}
}

// TestRebindKeepsTheCredentialsWhenTheKeyIsTaken pins the order of the two writes:
// the target key is confirmed free before anything irreversible happens. A taken
// key is an ordinary administrative input conflict; it must not leave the slot on
// its old key with the old credentials already revoked.
func TestRebindKeepsTheCredentialsWhenTheKeyIsTaken(t *testing.T) {
	a := openTemp(t)
	ctx := context.Background()
	device := createTestDevice(t, a, "laptop", "a = 1\n")
	other := createTestDevice(t, a, "other", "a = 1\n")
	// 一张已完成的凭据：换钥匙成功时它会被撤销并删行，被拒绝时应当原样留着。
	if err := a.database.BeginCredential("cr_old", device.PublicID, 1, 3600); err != nil {
		t.Fatalf("BeginCredential() error: %v", err)
	}
	if _, err := a.RebindDevice(ctx, device.PublicID, other.Pubkey); !errors.Is(err, ErrPubkeyTaken) {
		t.Fatalf("RebindDevice() to a taken key = %v, want ErrPubkeyTaken", err)
	}
	rows, err := a.database.ListCredentials(device.PublicID)
	if err != nil {
		t.Fatalf("ListCredentials() error: %v", err)
	}
	if len(rows) != 1 {
		t.Fatalf("credentials after a refused rebind = %+v, want the old row kept", rows)
	}
}

// TestDeleteRemovesTheSlot pins the deletion: the key stops naming anything, so
// a later signed request is answered as unauthorized (ErrNotFound at this layer)
// and the slot cannot be deleted twice.
func TestDeleteRemovesTheSlot(t *testing.T) {
	a := openTemp(t)
	ctx := context.Background()
	device := createTestDevice(t, a, "laptop", "a = 1\n")
	if _, err := a.DeleteDevice(ctx, device.PublicID); err != nil {
		t.Fatalf("DeleteDevice() error: %v", err)
	}
	if _, found, err := a.DeviceByID(device.PublicID); err != nil || found {
		t.Fatalf("deleted device still present: found %v, %v", found, err)
	}
	if _, found, err := a.DeviceByPubkey(device.Pubkey); err != nil || found {
		t.Fatalf("DeviceByPubkey() after delete = found %v, %v", found, err)
	}
	if _, err := a.Heartbeat(ctx, authOf(device), HeartbeatObservation{}); !errors.Is(err, ErrNotFound) {
		t.Fatalf("Heartbeat() of a deleted slot = %v, want ErrNotFound", err)
	}
	if _, err := a.DeleteDevice(ctx, device.PublicID); !errors.Is(err, ErrNotFound) {
		t.Fatalf("DeleteDevice(unknown) = %v, want ErrNotFound", err)
	}
}

func TestUpdateDeviceConfig(t *testing.T) {
	a := openTemp(t)
	device := createTestDevice(t, a, "laptop", "a = 1\n")
	if _, err := a.Heartbeat(t.Context(), authOf(device), HeartbeatObservation{
		Hostname: "OLD-HOST", ConfigHash: core.Hash("a = 1\n"), IP: "10.0.0.1",
	}); err != nil {
		t.Fatalf("Heartbeat() error: %v", err)
	}
	before, found, err := a.DeviceByID(device.PublicID)
	if err != nil || !found {
		t.Fatalf("DeviceByID() = found %v, %v", found, err)
	}
	const next = "a = 2\n"
	updated, err := a.UpdateDevice(device.PublicID, "renamed", next, AutoUpdateChoice{})
	if err != nil {
		t.Fatalf("UpdateDevice() error: %v", err)
	}
	if updated.Name != "renamed" || updated.ConfigHash != core.Hash(next) || updated.ConfigTOML != next {
		t.Fatalf("updated = %+v", updated)
	}
	// 配置编辑只写自己那几列：身份、观测与创建时间原样留着。
	if updated.Pubkey != before.Pubkey || updated.Hostname != before.Hostname ||
		updated.CreatedAt != before.CreatedAt || updated.LastSeenAt != before.LastSeenAt ||
		updated.LastIP != before.LastIP || updated.LastConfigHash != before.LastConfigHash {
		t.Fatalf("UpdateDevice() touched columns it does not own: %+v -> %+v", before, updated)
	}
	if _, err := a.UpdateDevice("d_missing", "name", next, AutoUpdateChoice{}); !errors.Is(err, ErrNotFound) {
		t.Fatalf("UpdateDevice(unknown) = %v, want ErrNotFound", err)
	}
}

// TestUpdateDeviceAutoUpdate pins the three states on the stored row: the field
// missing leaves the column alone, null puts it back to following the package,
// and true/false force the device's own answer.
func TestUpdateDeviceAutoUpdate(t *testing.T) {
	a := openTemp(t)
	device := createTestDevice(t, a, "laptop", "a = 1\n")
	if device.AutoUpdate != nil {
		t.Fatalf("new device autoUpdate = %v, want nil (follow the package)", *device.AutoUpdate)
	}

	forced := true
	stored, err := a.UpdateDevice(device.PublicID, "laptop", "a = 1\n", AutoUpdateChoice{Set: true, Value: &forced})
	if err != nil || stored.AutoUpdate == nil || !*stored.AutoUpdate {
		t.Fatalf("forced automatic = %+v (%v), want true", stored.AutoUpdate, err)
	}

	// 请求里没带这个字段：这一列保持原样。
	kept, err := a.UpdateDevice(device.PublicID, "laptop", "a = 2\n", AutoUpdateChoice{})
	if err != nil || kept.AutoUpdate == nil || !*kept.AutoUpdate {
		t.Fatalf("update without the field = %+v (%v), want the override kept", kept.AutoUpdate, err)
	}

	// null：恢复跟随发布包。
	back, err := a.UpdateDevice(device.PublicID, "laptop", "a = 2\n", AutoUpdateChoice{Set: true})
	if err != nil || back.AutoUpdate != nil {
		t.Fatalf("null override = %+v (%v), want follow (nil)", back.AutoUpdate, err)
	}

	manual := false
	if _, err := a.UpdateDevice(device.PublicID, "laptop", "a = 2\n", AutoUpdateChoice{Set: true, Value: &manual}); err != nil {
		t.Fatalf("forced manual error: %v", err)
	}
	reloaded, found, err := a.DeviceByID(device.PublicID)
	if err != nil || !found || reloaded.AutoUpdate == nil || *reloaded.AutoUpdate {
		t.Fatalf("forced manual = %+v (%v), want false", reloaded.AutoUpdate, err)
	}
}

func TestDeviceLimitApplies(t *testing.T) {
	a := openTemp(t)
	for i := range MaxDevices {
		pubkey, _ := testKeypair(t)
		if _, err := a.CreateDevice(t.Context(), fmt.Sprintf("dev-%03d", i), "a = 1\n", pubkey); err != nil {
			t.Fatalf("CreateDevice(%d) error: %v", i, err)
		}
	}
	pubkey, _ := testKeypair(t)
	if _, err := a.CreateDevice(t.Context(), "overflow", "a = 1\n", pubkey); !errors.Is(err, ErrLimit) {
		t.Fatalf("CreateDevice() over limit = %v, want ErrLimit", err)
	}
}

// TestDerivedStates pins the two states derived from a row: online/offline from
// last_seen_at (there is no pending), and current/stale from the reported hashes.
func TestDerivedStates(t *testing.T) {
	now := time.Unix(1_732_400_000, 0)
	device := dbDevice("d_1", now.Unix())
	device.ConfigHash = "aaaa"
	device.LastConfigHash = "aaaa"
	if got := DeviceStatus(device, now); got != "online" {
		t.Fatalf("status = %q, want online", got)
	}
	if got := DeviceStatus(device, now.Add(OnlineWindow)); got != "offline" {
		t.Fatalf("status after window = %q, want offline", got)
	}
	// 新建槽位还没有心跳：last_seen_at = 0，状态只有 offline 这一种。
	fresh := dbDevice("d_new", 0)
	if got := DeviceStatus(fresh, now); got != "offline" {
		t.Fatalf("status of an unheard slot = %q, want offline", got)
	}
	if got := ConfigState(device); got != "current" {
		t.Fatalf("config state = %q, want current", got)
	}
	device.LastConfigHash = "bbbb"
	if got := ConfigState(device); got != "stale" {
		t.Fatalf("config state = %q, want stale", got)
	}
	settings := dbRelease("2026.11.24-4")
	device.LastPlatform = "windows/amd64"
	device.LastAppVersion = "2026.11.24-4"
	if got := AppState(device, settings); got != "current" {
		t.Fatalf("app state = %q, want current", got)
	}
	device.LastAppVersion = "2026.11.23-9"
	if got := AppState(device, settings); got != "stale" {
		t.Fatalf("app state = %q, want stale", got)
	}
	// 比发布新（回滚过发布、手工装过新包）也是 current：控制面只要求升级。
	device.LastAppVersion = "2026.11.25-1"
	if got := AppState(device, settings); got != "current" {
		t.Fatalf("app state of a newer device = %q, want current", got)
	}
	if got := AppState(device, db.Release{}); got != "current" {
		t.Fatalf("app state without a release = %q, want current", got)
	}
	// 没有发布时，连平台都还没上报的设备也算 current：不存在可更新到的版本。
	unknown := device
	unknown.LastPlatform = ""
	unknown.LastAppVersion = ""
	if got := AppState(unknown, db.Release{}); got != "current" {
		t.Fatalf("app state of a device without a platform and no release = %q, want current", got)
	}
	if got := AppState(unknown, dbRelease("2026.11.24-4")); got != "stale" {
		t.Fatalf("app state of a device without a platform = %q, want stale", got)
	}
}

func dbDevice(publicID string, seenAt int64) db.Device {
	return db.Device{PublicID: publicID, LastSeenAt: seenAt}
}

func dbRelease(version string) db.Release {
	return db.Release{Platform: "windows/amd64", Client: &db.ClientSlot{Version: version}}
}

// TestOpenLeavesStoredConfigHashAlone pins that startup no longer repairs data:
// the row keeps the digest it was written with. A changed hash algorithm is a
// manual migration, not a silent rewrite on boot.
func TestOpenLeavesStoredConfigHashAlone(t *testing.T) {
	dir := t.TempDir()
	const toml = "hostname = \"auto\""
	first, err := Open(dir, Options{})
	if err != nil {
		t.Fatalf("Open() error: %v", err)
	}
	device := createTestDevice(t, first, "laptop", toml)
	stored := core.Hash(toml + "\n")
	if stored == core.Hash(toml) {
		t.Fatalf("the two digests are equal, the test proves nothing")
	}
	if _, err := first.database.UpdateConfig(device.PublicID, db.DeviceConfig{
		Name:       device.Name,
		ConfigTOML: device.ConfigTOML,
		ConfigHash: stored,
	}); err != nil {
		t.Fatalf("store a digest written by an older algorithm: %v", err)
	}
	if err := first.Close(); err != nil {
		t.Fatalf("Close() error: %v", err)
	}

	second, err := Open(dir, Options{})
	if err != nil {
		t.Fatalf("reopen: %v", err)
	}
	t.Cleanup(func() { _ = second.Close() })
	reloaded, found, err := second.DeviceByID(device.PublicID)
	if err != nil || !found {
		t.Fatalf("DeviceByID() = found %v, %v", found, err)
	}
	if reloaded.ConfigHash != stored {
		t.Fatalf("config hash = %q, want the stored %q kept", reloaded.ConfigHash, stored)
	}
}

// TestCreateAndRebindShareThePubkeyOwnership pins the ownership boundary: 一条换
// 钥匙在确认目标空闲之后、提交之前撤销旧凭据；同一段窗口里创建槽位不能把同一把
// 钥匙再许给别人，否则换钥匙会在不可逆的撤销之后才撞上唯一约束。
func TestCreateAndRebindShareThePubkeyOwnership(t *testing.T) {
	a := openCredentialTemp(t)
	ctx := context.Background()
	device := createTestDevice(t, a, "laptop", "a = 1\n")
	if _, err := a.IssueCredential(ctx, device.PublicID); err != nil {
		t.Fatalf("IssueCredential() error: %v", err)
	}
	next, _ := testKeypair(t)
	// 让撤销停在种子那一步：换钥匙此时已经确认目标空闲，但还没有提交。
	t.Setenv(fakecli.DelayEnv, "300")
	rebound := make(chan error, 1)
	go func() {
		_, err := a.RebindDevice(ctx, device.PublicID, next)
		rebound <- err
	}()
	time.Sleep(100 * time.Millisecond)

	if _, err := a.CreateDevice(t.Context(), "created-concurrently", "a = 1\n", next); !errors.Is(err, ErrPubkeyTaken) {
		t.Fatalf("CreateDevice() with the key an in-flight rebind is taking = %v, want ErrPubkeyTaken", err)
	}
	if err := <-rebound; err != nil {
		t.Fatalf("RebindDevice() error: %v", err)
	}
	stored, found, err := a.DeviceByID(device.PublicID)
	if err != nil || !found || stored.Pubkey != next {
		t.Fatalf("rebound device = %+v, found %v, %v; want the new key", stored, found, err)
	}
	rows, err := a.database.ListCredentials(device.PublicID)
	if err != nil {
		t.Fatalf("ListCredentials() error: %v", err)
	}
	if len(rows) != 0 {
		t.Fatalf("credentials of the replaced key survived the rebind: %+v", rows)
	}
}

// TestConcurrentRebindsToTheSameKey pins the failed half: 两次换钥匙抢同一把目标
// 钥匙时，后到的在撤销任何凭据之前就被拒绝，它的槽位与凭据保持原样。
func TestConcurrentRebindsToTheSameKey(t *testing.T) {
	a := openCredentialTemp(t)
	ctx := context.Background()
	first := createTestDevice(t, a, "first", "a = 1\n")
	second := createTestDevice(t, a, "second", "a = 1\n")
	for _, device := range []db.Device{first, second} {
		if _, err := a.IssueCredential(ctx, device.PublicID); err != nil {
			t.Fatalf("IssueCredential(%s) error: %v", device.PublicID, err)
		}
	}
	next, _ := testKeypair(t)
	t.Setenv(fakecli.DelayEnv, "300")
	firstErr := make(chan error, 1)
	go func() {
		_, err := a.RebindDevice(ctx, first.PublicID, next)
		firstErr <- err
	}()
	time.Sleep(100 * time.Millisecond)

	if _, err := a.RebindDevice(ctx, second.PublicID, next); !errors.Is(err, ErrPubkeyTaken) {
		t.Fatalf("RebindDevice() to a key an in-flight rebind is taking = %v, want ErrPubkeyTaken", err)
	}
	if err := <-firstErr; err != nil {
		t.Fatalf("the first RebindDevice() error: %v", err)
	}
	stored, found, err := a.DeviceByID(second.PublicID)
	if err != nil || !found || stored.Pubkey != second.Pubkey {
		t.Fatalf("the refused rebind changed the slot: %+v, found %v, %v", stored, found, err)
	}
	rows, err := a.database.ListCredentials(second.PublicID)
	if err != nil {
		t.Fatalf("ListCredentials() error: %v", err)
	}
	if len(rows) != 1 {
		t.Fatalf("credentials of the refused slot = %+v, want the one it had", rows)
	}
}

// TestRebindCommitFailureRecoversOnTheNextHeartbeat pins the recovery semantics:
// 外部撤销已经发生而绑定没有提交时，槽位留在旧钥匙上、名下已无凭据；下一轮心跳
// 按「上报的 id 不在记录里」立即补签，不需要人工恢复。这里用直接写库模拟归属锁
// 挡不住的另一个写者（数据库唯一约束仍是最后一道）。
func TestRebindCommitFailureRecoversOnTheNextHeartbeat(t *testing.T) {
	a := openCredentialTemp(t)
	ctx := context.Background()
	device := createTestDevice(t, a, "laptop", "a = 1\n")
	issued, err := a.IssueCredential(ctx, device.PublicID)
	if err != nil {
		t.Fatalf("IssueCredential() error: %v", err)
	}
	next, _ := testKeypair(t)
	t.Setenv(fakecli.DelayEnv, "300")
	rebound := make(chan error, 1)
	go func() {
		_, err := a.RebindDevice(ctx, device.PublicID, next)
		rebound <- err
	}()
	time.Sleep(100 * time.Millisecond)
	// 另一个写者在归属确认与提交之间占走了目标钥匙。
	other := db.Device{
		PublicID:   "d_other",
		Name:       "other",
		Pubkey:     next,
		ConfigTOML: "a = 1\n",
		ConfigHash: core.Hash("a = 1\n"),
	}
	if err := a.database.Create(other, MaxDevices); err != nil {
		t.Fatalf("Create() of the interfering writer: %v", err)
	}
	if err := <-rebound; !errors.Is(err, ErrPubkeyTaken) {
		t.Fatalf("RebindDevice() that lost the commit = %v, want ErrPubkeyTaken", err)
	}
	stored, found, err := a.DeviceByID(device.PublicID)
	if err != nil || !found || stored.Pubkey != device.Pubkey {
		t.Fatalf("the failed rebind changed the slot: %+v, found %v, %v", stored, found, err)
	}
	rows, err := a.database.ListCredentials(device.PublicID)
	if err != nil {
		t.Fatalf("ListCredentials() error: %v", err)
	}
	if len(rows) != 0 {
		t.Fatalf("credentials after the external revoke = %+v, want none", rows)
	}

	recovered, err := a.Heartbeat(ctx, authOf(device), HeartbeatObservation{
		CredentialID: issued.ID,
		ConfigHash:   device.ConfigHash,
		Platform:     "windows/amd64",
	})
	if err != nil {
		t.Fatalf("Heartbeat() after the failed rebind: %v", err)
	}
	if recovered.Credential == nil || recovered.Credential.ID == issued.ID {
		t.Fatalf("recovery credential = %+v, want a new one without waiting for the cooldown", recovered.Credential)
	}
}

// TestPubkeyOwnershipWaitIsCancellable pins the lifetime of the ownership lock: 等待
// 跟着请求结束，排队中的创建不会在请求放弃之后继续占着处理额度。
func TestPubkeyOwnershipWaitIsCancellable(t *testing.T) {
	a := openTemp(t)
	unlock, err := a.pubkeyOwnership.lock(context.Background())
	if err != nil {
		t.Fatalf("lock() error: %v", err)
	}
	defer unlock()

	ctx, cancel := context.WithCancel(context.Background())
	cancel()
	pubkey, _ := testKeypair(t)
	done := make(chan error, 1)
	go func() {
		_, err := a.CreateDevice(ctx, "queued", "a = 1\n", pubkey)
		done <- err
	}()
	select {
	case err := <-done:
		if !errors.Is(err, context.Canceled) {
			t.Fatalf("CreateDevice() waiting for the ownership lock = %v, want context.Canceled", err)
		}
	case <-time.After(5 * time.Second):
		t.Fatal("CreateDevice() kept waiting after its request was cancelled")
	}
	// 请求放弃之后没有留下槽位。
	if devices, err := a.ListDevices(); err != nil || len(devices) != 0 {
		t.Fatalf("devices = %+v, %v; want none", devices, err)
	}
}
