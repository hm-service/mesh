package app

import (
	"context"
	"encoding/base64"
	"errors"
	"fmt"
	"os"
	"strconv"
	"strings"
	"testing"
	"time"

	"mesh-server/db"
	"mesh-server/internal/fakecli"
)

// openCredentialTemp opens a control plane whose easytier-cli is the test binary
// itself, so issuance runs through the real subprocess path without a seed.
func openCredentialTemp(t *testing.T) *App {
	t.Helper()
	self, err := os.Executable()
	if err != nil {
		t.Fatalf("locate test binary: %v", err)
	}
	instance, err := Open(t.TempDir(), Options{CredentialCLI: self, CredentialRPC: "127.0.0.1:15889"})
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

// TestIssueCredentialReturnsItsOwnID pins F2: the answer of one issuance carries
// the id of that same issuance, not whatever the table holds afterwards. 交付对象
// 只有信封，测试按客户端的方式解封后核对私钥。
func TestIssueCredentialReturnsItsOwnID(t *testing.T) {
	a := openCredentialTemp(t)
	device, priv := createTestDeviceKeyed(t, a, "laptop", "a = 1\n")
	issued, err := a.IssueCredential(context.Background(), device.PublicID)
	if err != nil {
		t.Fatalf("IssueCredential() error: %v", err)
	}
	if issued.ID == "" || issued.Sealed == "" || issued.Expiry == 0 {
		t.Fatalf("issued = %+v, want id, sealed secret and expiry", issued)
	}
	if got, want := deliveredSecret(t, priv, &issued), wantSecret(t, issued.ID); string(got) != string(want) {
		t.Fatalf("answer the seed generated for %q carries another secret", issued.ID)
	}
	latest, err := a.LatestCredential(device.PublicID)
	if err != nil {
		t.Fatalf("LatestCredential() error: %v", err)
	}
	if latest.CredentialID != issued.ID || latest.ExpiresAt != issued.Expiry {
		t.Fatalf("stored = %+v, issued = %+v", latest, issued)
	}
}

// TestIssueCredentialRejectsAnAnswerForAnotherID pins the identity half of the
// issue contract: the control plane chose the id before it asked the seed, so an
// answer carrying another id describes a credential that no local row accounts
// for. It must not be finished, stored or handed out; the compensation revokes it
// along with the intent id and drops the intent row.
func TestIssueCredentialRejectsAnAnswerForAnotherID(t *testing.T) {
	t.Setenv(fakecli.IDEnv, "11111111-2222-4333-8444-555555555555")
	a := openCredentialTemp(t)
	device := createTestDevice(t, a, "laptop", "a = 1\n")
	issued, err := a.IssueCredential(context.Background(), device.PublicID)
	if err == nil {
		t.Fatalf("IssueCredential() with an answer for another id = %+v, want an error", issued)
	}
	if issued.ID != "" || issued.Sealed != "" {
		t.Fatalf("a rejected issuance returned a delivery: %+v", issued)
	}
	if _, err := a.LatestCredential(device.PublicID); !errors.Is(err, db.ErrCredentialNotFound) {
		t.Fatalf("LatestCredential() after a rejected issuance = %v, want ErrCredentialNotFound", err)
	}
	rows, err := a.database.ListCredentials(device.PublicID)
	if err != nil {
		t.Fatalf("ListCredentials() error: %v", err)
	}
	if len(rows) != 0 {
		t.Fatalf("rows after a rejected issuance = %+v, want none", rows)
	}
}

// TestIssueCredentialRejectsAMalformedSecret pins the key half: the seed's answer
// is handed to the client verbatim, so a value that is not a base64 32-byte
// X25519 private key would leave the device unable to start its core while the
// control plane recorded the credential as issued.
func TestIssueCredentialRejectsAMalformedSecret(t *testing.T) {
	cases := []struct {
		name   string
		secret string
	}{
		{"not base64", "not-a-key"},
		{"too short", base64.StdEncoding.EncodeToString(make([]byte, 16))},
		{"too long", base64.StdEncoding.EncodeToString(make([]byte, 64))},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			t.Setenv(fakecli.SecretEnv, tc.secret)
			a := openCredentialTemp(t)
			device := createTestDevice(t, a, "laptop", "a = 1\n")
			if issued, err := a.IssueCredential(context.Background(), device.PublicID); err == nil {
				t.Fatalf("IssueCredential() with a %s secret = %+v, want an error", tc.name, issued)
			}
			if _, err := a.LatestCredential(device.PublicID); !errors.Is(err, db.ErrCredentialNotFound) {
				t.Fatalf("LatestCredential() after a rejected issuance = %v, want ErrCredentialNotFound", err)
			}
		})
	}
}

// TestIssueCredentialRejectsAnExpiryOutsideTheRequest pins the lifetime half: the
// seed is asked for CredentialTTL, so an answer that expires noticeably earlier or
// later is not this request's result. Accepting it would put the seed, the local
// record and the client's copy on different schedules.
func TestIssueCredentialRejectsAnExpiryOutsideTheRequest(t *testing.T) {
	cases := []struct {
		name string
		at   time.Time
	}{
		{"an hour short", time.Now().Add(CredentialTTL - time.Hour)},
		{"an hour long", time.Now().Add(CredentialTTL + time.Hour)},
		{"already expired", time.Now().Add(-time.Minute)},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			t.Setenv(fakecli.ExpiryEnv, strconv.FormatInt(tc.at.Unix(), 10))
			a := openCredentialTemp(t)
			device := createTestDevice(t, a, "laptop", "a = 1\n")
			if issued, err := a.IssueCredential(context.Background(), device.PublicID); err == nil {
				t.Fatalf("IssueCredential() with an expiry %s = %+v, want an error", tc.name, issued)
			}
			if _, err := a.LatestCredential(device.PublicID); !errors.Is(err, db.ErrCredentialNotFound) {
				t.Fatalf("LatestCredential() after a rejected issuance = %v, want ErrCredentialNotFound", err)
			}
		})
	}
}

// TestConfirmationRevokesEveryOther pins the switch through the business entry:
// only the credential the device reports as its newest is kept, and the others are
// revoked and dropped. 报上旧的那张不确认，只重发最新那张的密文。
func TestConfirmationRevokesEveryOther(t *testing.T) {
	a := openCredentialTemp(t)
	device := createTestDevice(t, a, "laptop", "a = 1\n")
	ctx := context.Background()
	first, err := a.Heartbeat(ctx, authOf(device), HeartbeatObservation{
		CredentialID: CredentialNone,
		ConfigHash:   device.ConfigHash,
		Platform:     "windows/amd64",
	})
	if err != nil || first.Credential == nil {
		t.Fatalf("first Heartbeat() = %+v, %v", first, err)
	}
	second, err := a.IssueCredential(ctx, device.PublicID)
	if err != nil {
		t.Fatal(err)
	}
	// 报上旧的那张：core 还没切换，一张都不能撤。
	if _, err := a.Heartbeat(ctx, authOf(device), HeartbeatObservation{
		CredentialID: first.Credential.ID,
		ConfigHash:   device.ConfigHash,
		Platform:     "windows/amd64",
	}); err != nil {
		t.Fatalf("Heartbeat() reporting the old credential: %v", err)
	}
	creds, err := a.database.ListCredentials(device.PublicID)
	if err != nil {
		t.Fatal(err)
	}
	if len(creds) != 2 {
		t.Fatalf("after reporting the old credential: %d rows, want 2", len(creds))
	}
	// 报上最新的那张：其余的连同种子上的凭据一起撤销。
	if _, err := a.Heartbeat(ctx, authOf(device), HeartbeatObservation{
		CredentialID: second.ID,
		ConfigHash:   device.ConfigHash,
		Platform:     "windows/amd64",
	}); err != nil {
		t.Fatalf("Heartbeat() reporting the newest credential: %v", err)
	}
	creds, err = a.database.ListCredentials(device.PublicID)
	if err != nil {
		t.Fatal(err)
	}
	if len(creds) != 1 || creds[0].CredentialID != second.ID {
		t.Fatalf("rows after confirming the newest = %+v, want only %q", creds, second.ID)
	}
}

// TestRevokeCredentialDeletesRows pins that revocation clears the local rows, so a
// later issuance starts from nothing instead of leaking stale rows forever.
func TestRevokeCredentialDeletesRows(t *testing.T) {
	a := openCredentialTemp(t)
	device := createTestDevice(t, a, "laptop", "a = 1\n")
	ctx := context.Background()
	for range 2 {
		if _, err := a.IssueCredential(ctx, device.PublicID); err != nil {
			t.Fatal(err)
		}
	}
	if err := a.RevokeCredential(ctx, device.PublicID); err != nil {
		t.Fatalf("RevokeCredential() error: %v", err)
	}
	if _, err := a.LatestCredential(device.PublicID); !errors.Is(err, db.ErrCredentialNotFound) {
		t.Fatalf("LatestCredential() after revoke = %v, want ErrCredentialNotFound", err)
	}
	// 没有记录时再撤一次什么也不做。
	if err := a.RevokeCredential(ctx, device.PublicID); err != nil {
		t.Fatalf("second RevokeCredential() error: %v", err)
	}
}

// TestRevokeCredentialHonorsContext pins F8: the revocation loop stops as soon as
// the caller's context is done instead of spending the per-call timeout on every
// credential. 撤销意图先落库，所以这一张即使还在库里也不再交付——它只等下一次
// 重试删除，不会退回成设备的有效凭据。
func TestRevokeCredentialHonorsContext(t *testing.T) {
	a := openCredentialTemp(t)
	device := createTestDevice(t, a, "laptop", "a = 1\n")
	issued, err := a.IssueCredential(context.Background(), device.PublicID)
	if err != nil {
		t.Fatalf("IssueCredential() error: %v", err)
	}
	// 种子变慢，而调用方的时限在撤销途中到期。
	t.Setenv(fakecli.DelayEnv, "500")
	ctx, cancel := context.WithTimeout(context.Background(), 50*time.Millisecond)
	defer cancel()
	if err := a.RevokeCredential(ctx, device.PublicID); err == nil {
		t.Fatal("RevokeCredential() with an expiring context returned nil")
	}
	rows, err := a.database.ListCredentials(device.PublicID)
	if err != nil {
		t.Fatalf("ListCredentials() error: %v", err)
	}
	if len(rows) != 1 || rows[0].CredentialID != issued.ID || rows[0].State != db.CredentialRevoking {
		t.Fatalf("rows after the interrupted revoke = %+v, want the one row marked for revocation", rows)
	}
	if _, err := a.LatestCredential(device.PublicID); !errors.Is(err, db.ErrCredentialNotFound) {
		t.Fatalf("LatestCredential() after the interrupted revoke = %v, want ErrCredentialNotFound", err)
	}
}

// TestRevokeCredentialRequiresChannel pins F4: with ET_CLI gone, a credential row
// that the seed still honours must make revoke and delete fail instead of
// reporting success. A device without credentials can still be deleted.
func TestRevokeCredentialRequiresChannel(t *testing.T) {
	dir := t.TempDir()
	self, err := os.Executable()
	if err != nil {
		t.Fatalf("locate test binary: %v", err)
	}
	withCLI, err := Open(dir, Options{CredentialCLI: self, CredentialRPC: "127.0.0.1:15889"})
	if err != nil {
		t.Fatalf("Open() error: %v", err)
	}
	device := createTestDevice(t, withCLI, "laptop", "a = 1\n")
	ctx := context.Background()
	if _, err := withCLI.IssueCredential(ctx, device.PublicID); err != nil {
		t.Fatal(err)
	}
	if err := withCLI.Close(); err != nil {
		t.Fatalf("Close() error: %v", err)
	}

	withoutCLI, err := Open(dir, Options{})
	if err != nil {
		t.Fatalf("reopen without a credential channel: %v", err)
	}
	t.Cleanup(func() { _ = withoutCLI.Close() })

	if err := withoutCLI.RevokeCredential(ctx, device.PublicID); !errors.Is(err, ErrCredentialChannelUnconfigured) {
		t.Fatalf("RevokeCredential() without a channel = %v, want ErrCredentialChannelUnconfigured", err)
	}
	if _, err := withoutCLI.LatestCredential(device.PublicID); err != nil {
		t.Fatalf("credential row disappeared after the refused revoke: %v", err)
	}
	if _, err := withoutCLI.DeleteDevice(ctx, device.PublicID); !errors.Is(err, ErrCredentialChannelUnconfigured) {
		t.Fatalf("DeleteDevice() without a channel = %v, want ErrCredentialChannelUnconfigured", err)
	}
	if _, found, err := withoutCLI.DeviceByID(device.PublicID); err != nil || !found {
		t.Fatalf("device disappeared after the refused delete: found %v, %v", found, err)
	}

	// 没有凭据记录的设备不需要通道，照删。
	plain := createTestDevice(t, withoutCLI, "plain", "a = 1\n")
	if _, err := withoutCLI.DeleteDevice(ctx, plain.PublicID); err != nil {
		t.Fatalf("DeleteDevice() of a device without credentials = %v, want success", err)
	}
}

// TestIssueCredentialRefusesFormalNode pins that a formal node never gets a
// credential: it authenticates with network_secret, the secret would be
// discarded, and the trusted list on the seed would keep a credential nobody
// holds.
func TestIssueCredentialRefusesFormalNode(t *testing.T) {
	a := openCredentialTemp(t)
	device := createTestDevice(t, a, "seed", "[network_identity]\nnetwork_secret = \"s\"\n")
	if _, err := a.IssueCredential(context.Background(), device.PublicID); !errors.Is(err, ErrFormalNode) {
		t.Fatalf("IssueCredential() = %v, want ErrFormalNode", err)
	}
	if _, err := a.LatestCredential(device.PublicID); !errors.Is(err, db.ErrCredentialNotFound) {
		t.Fatalf("LatestCredential() = %v, want ErrCredentialNotFound", err)
	}
}

// TestRevokeMechanismStopsWhenTheCallerIsDone pins F2 of the 2026-11-27T05-45-47+0800_a6b688
// review. 撤销一批凭据走同一条带总时限的路径：调用方取消之后逐张撤销立刻停手，
// 而不是把一张心跳压到 N×15 秒（种子变慢时那条路径占着设备面的并发槽位）。
func TestRevokeMechanismStopsWhenTheCallerIsDone(t *testing.T) {
	a := openCredentialTemp(t)
	device := createTestDevice(t, a, "laptop", "a = 1\n")
	issued, err := a.IssueCredential(context.Background(), device.PublicID)
	if err != nil {
		t.Fatalf("IssueCredential() error: %v", err)
	}

	ctx, cancel := context.WithCancel(context.Background())
	cancel()
	done, err := a.revokeCredentials(ctx, device.PublicID, []string{issued.ID})
	if err == nil {
		t.Fatal("revokeCredentials() with a cancelled context returned nil")
	}
	if done.has(issued.ID) {
		t.Fatalf("a cancelled revoke reported %q as confirmed", issued.ID)
	}
	// 撤销没成功就不删行：记录还在，下一轮心跳还能再撤一次；它已经是待撤销，
	// 因此不会再被当成设备的凭据交出去。
	if _, err := a.LatestCredential(device.PublicID); !errors.Is(err, db.ErrCredentialNotFound) {
		t.Fatalf("LatestCredential() after a failed revoke = %v, want ErrCredentialNotFound", err)
	}
	rows, err := a.database.ListCredentials(device.PublicID)
	if err != nil {
		t.Fatalf("ListCredentials() error: %v", err)
	}
	if len(rows) != 1 || rows[0].State != db.CredentialRevoking {
		t.Fatalf("rows after a failed revoke = %+v, want the row kept for the next retry", rows)
	}
}

// TestDeleteSerialisesWithAnIssuance pins the S1 invariant: a delete that arrives
// while an issuance is waiting for the seed must not leave a credential the seed
// honours after the device row is gone. The device lock makes the delete wait for
// the issuance, and its revocation then covers the credential that was just
// created.
func TestDeleteSerialisesWithAnIssuance(t *testing.T) {
	t.Setenv(fakecli.DelayEnv, "300")
	a := openCredentialTemp(t)
	device := createTestDevice(t, a, "laptop", "a = 1\n")
	issued := make(chan CredentialDelivery, 1)
	issuedErr := make(chan error, 1)
	go func() {
		credential, err := a.IssueCredential(context.Background(), device.PublicID)
		issued <- credential
		issuedErr <- err
	}()
	// 让签发先拿到锁并卡在种子那一步。
	time.Sleep(100 * time.Millisecond)
	started := time.Now()
	if _, err := a.DeleteDevice(context.Background(), device.PublicID); err != nil {
		t.Fatalf("DeleteDevice() error: %v", err)
	}
	waited := time.Since(started)

	credential, err := <-issued, <-issuedErr
	if err != nil {
		t.Fatalf("IssueCredential() error: %v", err)
	}
	if credential.ID == "" {
		t.Fatal("the issuance returned no credential")
	}
	// 删除必须排在签发之后：签发占着种子的那一步整整 300ms。
	if waited < 150*time.Millisecond {
		t.Fatalf("DeleteDevice() returned after %v, want it to wait for the in-flight issuance", waited)
	}
	rows, err := a.database.ListCredentials(device.PublicID)
	if err != nil {
		t.Fatalf("ListCredentials() error: %v", err)
	}
	if len(rows) != 0 {
		t.Fatalf("credentials left after delete = %+v, want none", rows)
	}
}

// TestFailedIssuanceLeavesNoIntentRow pins the compensation half of the intent
// row: the seed failed, so the row is revoked and dropped instead of lingering
// as an orphan nobody can account for.
func TestFailedIssuanceLeavesNoIntentRow(t *testing.T) {
	t.Setenv(fakecli.FailGenerateEnv, "1")
	a := openCredentialTemp(t)
	device := createTestDevice(t, a, "laptop", "a = 1\n")
	if _, err := a.IssueCredential(context.Background(), device.PublicID); err == nil {
		t.Fatal("IssueCredential() with a failing seed returned nil")
	}
	rows, err := a.database.ListCredentials(device.PublicID)
	if err != nil {
		t.Fatalf("ListCredentials() error: %v", err)
	}
	if len(rows) != 0 {
		t.Fatalf("rows after a failed issuance = %+v, want none", rows)
	}
}

// TestCLIFailureOutputIsBounded pins the first half of F6: a CLI that floods
// stderr must not be read without a bound, and the message must say the output
// was cut instead of looking like a complete answer.
func TestCLIFailureOutputIsBounded(t *testing.T) {
	t.Setenv(fakecli.FailGenerateEnv, "1")
	t.Setenv(fakecli.StderrBytesEnv, "1048576")
	a := openCredentialTemp(t)
	device := createTestDevice(t, a, "laptop", "a = 1\n")
	_, err := a.IssueCredential(context.Background(), device.PublicID)
	if err == nil {
		t.Fatal("IssueCredential() with a noisy failing seed returned nil")
	}
	if !strings.Contains(err.Error(), "输出已截断") {
		t.Fatalf("error = %q, want it to report the truncation", err)
	}
	// 1 MiB 的 stderr 只留预算内的那一段，错误信息跟着一起受限。
	if len(err.Error()) > credentialCLIOutputLimit+1024 {
		t.Fatalf("error is %d bytes, want at most the %d-byte budget", len(err.Error()), credentialCLIOutputLimit)
	}
}

// TestCLILeavesNoPipeToWaitFor pins the second half of F6: a child that inherited
// the pipes keeps them open after the CLI exits. Waiting for the pipes must be
// bounded by the pipe deadline instead of following that child's lifetime.
func TestCLILeavesNoPipeToWaitFor(t *testing.T) {
	t.Setenv(fakecli.HoldPipeEnv, "6000")
	a := openCredentialTemp(t)
	device := createTestDevice(t, a, "laptop", "a = 1\n")
	started := time.Now()
	_, err := a.IssueCredential(context.Background(), device.PublicID)
	elapsed := time.Since(started)
	if err == nil {
		t.Fatal("IssueCredential() returned nil while a child still held the pipes")
	}
	if !strings.Contains(err.Error(), "easytier-cli 失败") {
		t.Fatalf("error = %q, want the CLI failure named", err)
	}
	// 孙进程要活 6 秒；没有管道时限时这里会等满它。
	if elapsed > 4*time.Second {
		t.Fatalf("issuance took %v, want it bounded by the pipe deadline", elapsed)
	}
}

// TestRebindRevokesTheOldCredentials pins the hand-over: the credentials were
// issued for the key being replaced, so pointing the slot at another key revokes
// them as well.
func TestRebindRevokesTheOldCredentials(t *testing.T) {
	a := openCredentialTemp(t)
	ctx := context.Background()
	device := createTestDevice(t, a, "laptop", "a = 1\n")
	if _, err := a.IssueCredential(ctx, device.PublicID); err != nil {
		t.Fatalf("IssueCredential() error: %v", err)
	}
	next, _ := testKeypair(t)
	if _, err := a.RebindDevice(ctx, device.PublicID, next); err != nil {
		t.Fatalf("RebindDevice() error: %v", err)
	}
	rows, err := a.database.ListCredentials(device.PublicID)
	if err != nil {
		t.Fatalf("ListCredentials() error: %v", err)
	}
	if len(rows) != 0 {
		t.Fatalf("credentials of the replaced key survived the rebind: %+v", rows)
	}
}

// TestRebindRefusedWhenTheCredentialsCannotBeRevoked pins the order of the
// hand-over: the slot is not given to the new key while the old one's credential
// may still be honoured by the seed. 撤销失败就不换。
func TestRebindRefusedWhenTheCredentialsCannotBeRevoked(t *testing.T) {
	dir := t.TempDir()
	self, err := os.Executable()
	if err != nil {
		t.Fatalf("locate test binary: %v", err)
	}
	withCLI, err := Open(dir, Options{CredentialCLI: self, CredentialRPC: "127.0.0.1:15889"})
	if err != nil {
		t.Fatalf("Open() error: %v", err)
	}
	ctx := context.Background()
	device := createTestDevice(t, withCLI, "laptop", "a = 1\n")
	if _, err := withCLI.IssueCredential(ctx, device.PublicID); err != nil {
		t.Fatal(err)
	}
	if err := withCLI.Close(); err != nil {
		t.Fatalf("Close() error: %v", err)
	}

	withoutCLI, err := Open(dir, Options{})
	if err != nil {
		t.Fatalf("reopen without a credential channel: %v", err)
	}
	t.Cleanup(func() { _ = withoutCLI.Close() })
	before, found, err := withoutCLI.DeviceByID(device.PublicID)
	if err != nil || !found {
		t.Fatalf("DeviceByID() = found %v, %v", found, err)
	}

	next, _ := testKeypair(t)
	if _, err := withoutCLI.RebindDevice(ctx, device.PublicID, next); !errors.Is(err, ErrCredentialChannelUnconfigured) {
		t.Fatalf("RebindDevice() without a channel = %v, want ErrCredentialChannelUnconfigured", err)
	}
	if after, found, err := withoutCLI.DeviceByID(device.PublicID); err != nil || !found || after != before {
		t.Fatalf("the refused key rebind wrote the row: %+v, found %v, %v", after, found, err)
	}
}

// TestCLIOutputBudgetIsPerStream pins the documented budget: every output stream
// has its own limit, so a full stderr does not truncate stdout. The stand-in
// writes stderr first, which a shared budget would turn into a truncated answer.
func TestCLIOutputBudgetIsPerStream(t *testing.T) {
	self, err := os.Executable()
	if err != nil {
		t.Fatalf("locate test binary: %v", err)
	}
	issuer := &credentialIssuer{cliPath: self, rpcAddr: "127.0.0.1:15889"}
	ctx := t.Context()
	t.Setenv(fakecli.StderrBytesEnv, strconv.Itoa(credentialCLIOutputLimit))
	t.Setenv(fakecli.StdoutBytesEnv, strconv.Itoa(credentialCLIOutputLimit))
	if _, err := issuer.run(ctx, "credential", "revoke", "probe"); err != nil {
		t.Fatalf("run() with both streams at their own limit = %v, want success", err)
	}
	// 一条流多一个字节就是截断：剪短的 stdout 解析不出答案。
	t.Setenv(fakecli.StdoutBytesEnv, strconv.Itoa(credentialCLIOutputLimit+1))
	_, err = issuer.run(ctx, "credential", "revoke", "probe")
	if err == nil {
		t.Fatal("run() with an over-budget stdout returned nil")
	}
	if !strings.Contains(err.Error(), "输出超过") {
		t.Fatalf("error = %q, want the output budget named", err)
	}
}

// TestIssuanceDropsAnExpiredIntentRow pins the intent-row cleanup through the
// real issuance: 意图行的 expires_at 就是这条意图的寿命，过了即失效；刚落下的是
// 正在进行的签发，不能动。
func TestIssuanceDropsAnExpiredIntentRow(t *testing.T) {
	a := openCredentialTemp(t)
	device := createTestDevice(t, a, "laptop", "a = 1\n")
	now := a.now().Unix()
	old := now - int64(credentialIntentTTL.Seconds()) - 60
	if err := a.database.BeginCredential("intent-old", device.PublicID, old, old+int64(credentialIntentTTL.Seconds())); err != nil {
		t.Fatalf("BeginCredential(old) error: %v", err)
	}
	if err := a.database.BeginCredential("intent-fresh", device.PublicID, now, now+int64(credentialIntentTTL.Seconds())); err != nil {
		t.Fatalf("BeginCredential(fresh) error: %v", err)
	}
	issued, err := a.IssueCredential(t.Context(), device.PublicID)
	if err != nil {
		t.Fatalf("IssueCredential() error: %v", err)
	}
	rows, err := a.database.ListCredentials(device.PublicID)
	if err != nil {
		t.Fatalf("ListCredentials() error: %v", err)
	}
	ids := map[string]bool{}
	for _, row := range rows {
		ids[row.CredentialID] = true
	}
	if ids["intent-old"] {
		t.Fatalf("rows after issuance = %+v, want the expired intent revoked", rows)
	}
	if !ids["intent-fresh"] || !ids[issued.ID] {
		t.Fatalf("rows after issuance = %+v, want the fresh intent and the new credential", rows)
	}
}

// TestHeartbeatTrimsOnlyTheRowsItMust pins the budget as a total-state invariant
// through the real heartbeat: 设备报着某一张时，其余未过期的已签发行都可以撤销；
// 但只撤够用的数量、从最旧的开始，留下的行数刚好给新的一张留位。
func TestHeartbeatTrimsOnlyTheRowsItMust(t *testing.T) {
	a := openCredentialTemp(t)
	device := createTestDevice(t, a, "laptop", "a = 1\n")
	now := a.now().Unix()
	var ids []string
	for i := 0; i < credentialBudget; i++ {
		id := fmt.Sprintf("cred-%02d", i)
		if err := a.database.BeginCredential(id, device.PublicID, now-3600, now+3600); err != nil {
			t.Fatalf("BeginCredential(%s) error: %v", id, err)
		}
		if err := a.database.FinishCredential(id, now+3600); err != nil {
			t.Fatalf("FinishCredential(%s) error: %v", id, err)
		}
		ids = append(ids, id)
	}
	keep := ids[0]
	latest := ids[len(ids)-1]
	// 冷却按最近一条记录的创建时间算：这些行都建在一小时前，补签不受冷却影响。
	result, err := a.Heartbeat(t.Context(), authOf(device), HeartbeatObservation{
		ConfigHash:   device.ConfigHash,
		Platform:     "windows/amd64",
		CredentialID: keep,
	})
	if err != nil {
		t.Fatalf("Heartbeat() error: %v", err)
	}
	if result.Credential == nil {
		t.Fatal("a full table did not answer with a credential")
	}
	rows, err := a.database.ListCredentials(device.PublicID)
	if err != nil {
		t.Fatalf("ListCredentials() error: %v", err)
	}
	if len(rows) > credentialBudget {
		t.Fatalf("rows after issuance = %d, want at most %d", len(rows), credentialBudget)
	}
	kept := map[string]bool{}
	for _, row := range rows {
		kept[row.CredentialID] = true
	}
	for _, id := range []string{keep, latest, result.Credential.ID} {
		if !kept[id] {
			t.Fatalf("%s missing after issuance: 最新、正在用的与新签发的那张都该在", id)
		}
	}
	// 只腾出一个位子：最旧的那张可撤销记录让位，其余旧签发还在。
	if kept[ids[1]] {
		t.Fatalf("rows after issuance = %+v, want only the oldest spare row revoked", rows)
	}
	for _, id := range ids[2:] {
		if !kept[id] {
			t.Fatalf("%s was revoked although the budget did not require it", id)
		}
	}
}

// TestIssuanceRefusedWhenTheBudgetIsHeldByIntents pins the refusal half: 未到期的
// 意图行可能指着种子上还没撤掉的凭据，不能删；它们占满预算时就不新增，等它们
// 到期或设备确认之后再说。
func TestIssuanceRefusedWhenTheBudgetIsHeldByIntents(t *testing.T) {
	a := openCredentialTemp(t)
	device := createTestDevice(t, a, "laptop", "a = 1\n")
	now := a.now().Unix()
	for i := 0; i < credentialBudget; i++ {
		id := fmt.Sprintf("intent-%02d", i)
		if err := a.database.BeginCredential(id, device.PublicID, now, now+int64(credentialIntentTTL.Seconds())); err != nil {
			t.Fatalf("BeginCredential(%s) error: %v", id, err)
		}
	}
	if _, err := a.IssueCredential(t.Context(), device.PublicID); !errors.Is(err, ErrCredentialBudget) {
		t.Fatalf("IssueCredential() = %v, want ErrCredentialBudget", err)
	}
	rows, err := a.database.ListCredentials(device.PublicID)
	if err != nil {
		t.Fatalf("ListCredentials() error: %v", err)
	}
	if len(rows) != credentialBudget {
		t.Fatalf("rows after a refused issuance = %d, want %d", len(rows), credentialBudget)
	}
}

// TestCompensationFailureBlocksFurtherIssuance pins the other half: 签发失败而补偿也
// 撤不掉时，意图行留着是对的，但它已经落成待撤销——既不再交付，也不再算作可用凭据；
// 下一次签发在清理时重试撤销，撤不掉就不新增新的一张。
func TestCompensationFailureBlocksFurtherIssuance(t *testing.T) {
	t.Setenv(fakecli.FailGenerateEnv, "1")
	// 所有撤销都失败：每次失败的补偿都留下一条待撤销的行。
	t.Setenv(fakecli.RevokeFailEnv, "-")
	a := openCredentialTemp(t)
	device := createTestDevice(t, a, "laptop", "a = 1\n")
	for i := 0; i < credentialBudget+2; i++ {
		if _, err := a.IssueCredential(t.Context(), device.PublicID); err == nil {
			t.Fatalf("issuance %d with a failing seed succeeded", i)
		}
		rows, err := a.database.ListCredentials(device.PublicID)
		if err != nil {
			t.Fatalf("ListCredentials() error: %v", err)
		}
		if len(rows) > 1 {
			t.Fatalf("rows after issuance %d = %d, want at most the one row the failed compensation left", i, len(rows))
		}
	}
	rows, err := a.database.ListCredentials(device.PublicID)
	if err != nil {
		t.Fatalf("ListCredentials() error: %v", err)
	}
	if len(rows) != 1 || rows[0].State != db.CredentialRevoking {
		t.Fatalf("rows after the compensation failures = %+v, want one row marked for revocation", rows)
	}
}

// TestCleanupFailureRefusesIssuance pins the safe-cleanup rule: 撤不掉的记录不能删，
// 它仍占预算；清理没有全部成功时拒绝新增，免得把「撤不掉的 id」越积越多。
func TestCleanupFailureRefusesIssuance(t *testing.T) {
	a := openCredentialTemp(t)
	device := createTestDevice(t, a, "laptop", "a = 1\n")
	now := a.now().Unix()
	// 一张已经到期的旧签发是清理目标；最新一张留着，两者都不需要设备报告。
	for _, row := range []struct {
		id     string
		expiry int64
	}{
		{"bad-1", now - 60},
		{"fresh-2", now + 3600},
	} {
		if err := a.database.BeginCredential(row.id, device.PublicID, now-7200, row.expiry); err != nil {
			t.Fatalf("BeginCredential(%s) error: %v", row.id, err)
		}
		if err := a.database.FinishCredential(row.id, row.expiry); err != nil {
			t.Fatalf("FinishCredential(%s) error: %v", row.id, err)
		}
	}
	t.Setenv(fakecli.RevokeFailEnv, "bad")
	if _, err := a.IssueCredential(t.Context(), device.PublicID); err == nil {
		t.Fatal("IssueCredential() with a failing cleanup returned nil")
	}
	rows, err := a.database.ListCredentials(device.PublicID)
	if err != nil {
		t.Fatalf("ListCredentials() error: %v", err)
	}
	if len(rows) != 2 {
		t.Fatalf("rows after a failed cleanup = %+v, want the failed row and the latest", rows)
	}
	for _, row := range rows {
		if row.CredentialID == "bad-1" && row.State != db.CredentialRevoking {
			t.Fatalf("the failing row = %+v, want it marked for the next retry", row)
		}
	}
}

// TestSealIsResentExactlyOnce pins the delivery cache: 同一张凭据的密文原样重发
// 一次，取走即删；再要一次就按「没送到」处理，回到冷却与正常签发。
func TestSealIsResentExactlyOnce(t *testing.T) {
	a := openCredentialTemp(t)
	device := createTestDevice(t, a, "laptop", "a = 1\n")
	ctx := context.Background()
	beat := func() *CredentialDelivery {
		t.Helper()
		result, err := a.Heartbeat(ctx, authOf(device), HeartbeatObservation{
			CredentialID: CredentialNone,
			ConfigHash:   device.ConfigHash,
			Platform:     "windows/amd64",
		})
		if err != nil {
			t.Fatalf("Heartbeat() error: %v", err)
		}
		return result.Credential
	}
	first := beat()
	if first == nil {
		t.Fatal("the first heartbeat carried no credential")
	}
	resent := beat()
	if resent == nil || resent.ID != first.ID || resent.Sealed != first.Sealed {
		t.Fatalf("resend = %+v, want the same id and envelope as %+v", resent, first)
	}
	if again := beat(); again != nil {
		t.Fatalf("the cache answered a second resend: %+v", again)
	}
	if left := sealCount(a); left != 0 {
		t.Fatalf("%d seals left after the single resend", left)
	}
}

// TestLifecycleEndReleasesTheSeal pins the cache lifetime: 确认、撤销与换钥匙都会
// 让密文失去交付资格，缓存不能留着它等下一次重发。
func TestLifecycleEndReleasesTheSeal(t *testing.T) {
	a := openCredentialTemp(t)
	device := createTestDevice(t, a, "laptop", "a = 1\n")
	ctx := context.Background()
	first, err := a.Heartbeat(ctx, authOf(device), HeartbeatObservation{
		CredentialID: CredentialNone,
		ConfigHash:   device.ConfigHash,
		Platform:     "windows/amd64",
	})
	if err != nil || first.Credential == nil {
		t.Fatalf("first Heartbeat() = %+v, %v", first, err)
	}
	// 确认之后密文已经用上：缓存释放。
	if _, err := a.Heartbeat(ctx, authOf(device), HeartbeatObservation{
		CredentialID: first.Credential.ID,
		ConfigHash:   device.ConfigHash,
		Platform:     "windows/amd64",
	}); err != nil {
		t.Fatalf("Heartbeat() reporting the credential: %v", err)
	}
	if left := sealCount(a); left != 0 {
		t.Fatalf("%d seals left after confirmation", left)
	}
	// 再签一张，然后撤销：记录与密文一起消失。
	if _, err := a.IssueCredential(ctx, device.PublicID); err != nil {
		t.Fatalf("IssueCredential() error: %v", err)
	}
	if left := sealCount(a); left != 1 {
		t.Fatalf("%d seals after an issuance, want 1", left)
	}
	if err := a.RevokeCredential(ctx, device.PublicID); err != nil {
		t.Fatalf("RevokeCredential() error: %v", err)
	}
	if left := sealCount(a); left != 0 {
		t.Fatalf("%d seals left after a revoke", left)
	}
	// 换钥匙同样释放。
	if _, err := a.IssueCredential(ctx, device.PublicID); err != nil {
		t.Fatalf("IssueCredential() error: %v", err)
	}
	next, _ := testKeypair(t)
	if _, err := a.RebindDevice(ctx, device.PublicID, next); err != nil {
		t.Fatalf("RebindDevice() error: %v", err)
	}
	if left := sealCount(a); left != 0 {
		t.Fatalf("%d seals left after a rebind", left)
	}
}

// sealCount 是测试对密文缓存的观察口，只在本包里用。
func sealCount(a *App) int {
	a.seals.mu.Lock()
	defer a.seals.mu.Unlock()
	return len(a.seals.entries)
}

// TestRevokeMechanismKeepsGoingAfterOneFailure pins the batch behaviour: 一张撤不掉
// 时其余几张仍然撤，失败的那张留在库里等下一次——「部分完成」的面越小越好。
func TestRevokeMechanismKeepsGoingAfterOneFailure(t *testing.T) {
	a := openCredentialTemp(t)
	device := createTestDevice(t, a, "laptop", "a = 1\n")
	now := a.now().Unix()
	for _, id := range []string{"bad-1", "good-2"} {
		if err := a.database.BeginCredential(id, device.PublicID, now, now+3600); err != nil {
			t.Fatalf("BeginCredential(%s) error: %v", id, err)
		}
		if err := a.database.FinishCredential(id, now+3600); err != nil {
			t.Fatalf("FinishCredential(%s) error: %v", id, err)
		}
	}
	t.Setenv(fakecli.RevokeFailEnv, "bad")
	done, err := a.revokeCredentials(t.Context(), device.PublicID, []string{"bad-1", "good-2"})
	if err == nil {
		t.Fatal("revokeCredentials() with one failing id returned nil")
	}
	if done.has("bad-1") || !done.has("good-2") {
		t.Fatalf("revoked = %v, want only good-2", done)
	}
	rows, err := a.database.ListCredentials(device.PublicID)
	if err != nil {
		t.Fatalf("ListCredentials() error: %v", err)
	}
	if len(rows) != 1 || rows[0].CredentialID != "bad-1" || rows[0].State != db.CredentialRevoking {
		t.Fatalf("rows after a partial revoke = %+v, want only bad-1 marked for the next retry", rows)
	}
}

// TestAdminRotationRefusesRatherThanRevoking pins the evidence half of the budget:
// 管理端轮换没有设备侧报告，未过期的已签发行可能正被使用；行数到顶时只能拒绝
// 新增，不能靠撤销旧凭据腾位子。
func TestAdminRotationRefusesRatherThanRevoking(t *testing.T) {
	a := openCredentialTemp(t)
	device := createTestDevice(t, a, "laptop", "a = 1\n")
	var issued []string
	for len(issued) < credentialBudget {
		delivery, err := a.IssueCredential(t.Context(), device.PublicID)
		if err != nil {
			t.Fatalf("IssueCredential() #%d error: %v", len(issued)+1, err)
		}
		issued = append(issued, delivery.ID)
	}
	if _, err := a.IssueCredential(t.Context(), device.PublicID); !errors.Is(err, ErrCredentialBudget) {
		t.Fatalf("IssueCredential() with a full table = %v, want ErrCredentialBudget", err)
	}
	rows, err := a.database.ListCredentials(device.PublicID)
	if err != nil {
		t.Fatalf("ListCredentials() error: %v", err)
	}
	if len(rows) != credentialBudget {
		t.Fatalf("rows after the refused rotation = %d, want %d", len(rows), credentialBudget)
	}
	kept := map[string]bool{}
	for _, row := range rows {
		kept[row.CredentialID] = true
	}
	for _, id := range issued {
		if !kept[id] {
			t.Fatalf("%s was revoked before the device confirmed anything: %+v", id, rows)
		}
	}
}

// TestRenewalKeepsTheCredentialInUse pins the renewal half: 进了续期窗口就签下一张，
// 但设备正在用的那张要留到它确认新凭据为止——续期不是撤销的时机。
func TestRenewalKeepsTheCredentialInUse(t *testing.T) {
	a := openCredentialTemp(t)
	device := createTestDevice(t, a, "laptop", "a = 1\n")
	now := a.now().Unix()
	expiry := now + int64(3*24*time.Hour/time.Second)
	if err := a.database.BeginCredential("cur-1", device.PublicID, now-3600, expiry); err != nil {
		t.Fatalf("BeginCredential() error: %v", err)
	}
	if err := a.database.FinishCredential("cur-1", expiry); err != nil {
		t.Fatalf("FinishCredential() error: %v", err)
	}
	result, err := a.Heartbeat(t.Context(), authOf(device), HeartbeatObservation{
		CredentialID: "cur-1",
		ConfigHash:   device.ConfigHash,
		Platform:     "windows/amd64",
	})
	if err != nil {
		t.Fatalf("Heartbeat() error: %v", err)
	}
	if result.Credential == nil || result.Credential.ID == "cur-1" {
		t.Fatalf("heartbeat in the renewal window = %+v, want the next credential", result.Credential)
	}
	rows, err := a.database.ListCredentials(device.PublicID)
	if err != nil {
		t.Fatalf("ListCredentials() error: %v", err)
	}
	states := map[string]string{}
	for _, row := range rows {
		states[row.CredentialID] = row.State
	}
	if states["cur-1"] != db.CredentialIssued {
		t.Fatalf("the credential the device runs was withdrawn by the renewal: %+v", rows)
	}
	if states[result.Credential.ID] != db.CredentialIssued {
		t.Fatalf("the renewed credential is not issued: %+v", rows)
	}
}

// TestStrayCredentialOfAnotherDeviceIsLeftAlone pins the ownership bound of the
// compensation: 答复里的另一个 id 先要归到本设备名下才可撤销，插不进去就说明它
// 已经有主人，那一行连同种子上的凭据都不许动。
func TestStrayCredentialOfAnotherDeviceIsLeftAlone(t *testing.T) {
	const stray = "22222222-3333-4444-8555-666666666666"
	a := openCredentialTemp(t)
	other := createTestDevice(t, a, "other", "a = 1\n")
	now := a.now().Unix()
	if err := a.database.BeginCredential(stray, other.PublicID, now, now+3600); err != nil {
		t.Fatalf("BeginCredential() error: %v", err)
	}
	if err := a.database.FinishCredential(stray, now+3600); err != nil {
		t.Fatalf("FinishCredential() error: %v", err)
	}
	t.Setenv(fakecli.IDEnv, stray)
	device := createTestDevice(t, a, "laptop", "a = 1\n")
	if issued, err := a.IssueCredential(t.Context(), device.PublicID); err == nil {
		t.Fatalf("IssueCredential() answered with an id of another device = %+v, want an error", issued)
	}
	rows, err := a.database.ListCredentials(other.PublicID)
	if err != nil {
		t.Fatalf("ListCredentials() error: %v", err)
	}
	if len(rows) != 1 || rows[0].CredentialID != stray || rows[0].State != db.CredentialIssued {
		t.Fatalf("rows of the other device = %+v, want its credential untouched", rows)
	}
	// 本次的意图行仍然被补偿掉：能撤的照撤。
	if rows, err := a.database.ListCredentials(device.PublicID); err != nil || len(rows) != 0 {
		t.Fatalf("rows of the issuing device = %+v, %v; want none", rows, err)
	}
}

// TestConfirmedRevocationSurvivesAFailedDelete pins F4: 种子已确认撤销而本地删除
// 失败时，那一行停待撤销并落库；重启之后它既不是设备的凭据，也不会被重发，下一次
// 心跳按「上报的 id 已作废」补签一张新的。
func TestConfirmedRevocationSurvivesAFailedDelete(t *testing.T) {
	dir := t.TempDir()
	self, err := os.Executable()
	if err != nil {
		t.Fatalf("locate test binary: %v", err)
	}
	options := Options{CredentialCLI: self, CredentialRPC: "127.0.0.1:15889"}
	before, err := Open(dir, options)
	if err != nil {
		t.Fatalf("Open() error: %v", err)
	}
	device := createTestDevice(t, before, "laptop", "a = 1\n")
	issued, err := before.IssueCredential(t.Context(), device.PublicID)
	if err != nil {
		t.Fatalf("IssueCredential() error: %v", err)
	}
	// 种子确认撤销，本地删除失败：这一行留在库里，但已经落成待撤销。
	if err := before.database.MarkCredentialRevoking(device.PublicID, issued.ID); err != nil {
		t.Fatalf("MarkCredentialRevoking() error: %v", err)
	}
	if err := before.Close(); err != nil {
		t.Fatalf("Close() error: %v", err)
	}

	after, err := Open(dir, options)
	if err != nil {
		t.Fatalf("reopen the data directory: %v", err)
	}
	t.Cleanup(func() { _ = after.Close() })
	if _, err := after.LatestCredential(device.PublicID); !errors.Is(err, db.ErrCredentialNotFound) {
		t.Fatalf("after the restart the withdrawn credential is still offered: %v", err)
	}
	// 设备还报着那张作废的 id：立即补签一张新的，不走冷却，也不重发旧的。
	result, err := after.Heartbeat(t.Context(), authOf(device), HeartbeatObservation{
		CredentialID: issued.ID,
		ConfigHash:   device.ConfigHash,
		Platform:     "windows/amd64",
	})
	if err != nil {
		t.Fatalf("Heartbeat() error: %v", err)
	}
	if result.Credential == nil || result.Credential.ID == issued.ID {
		t.Fatalf("heartbeat answering with a withdrawn id = %+v, want a fresh credential", result.Credential)
	}
	rows, err := after.database.ListCredentials(device.PublicID)
	if err != nil {
		t.Fatalf("ListCredentials() error: %v", err)
	}
	if len(rows) != 1 || rows[0].CredentialID != result.Credential.ID {
		t.Fatalf("rows after the recovery = %+v, want only the new credential", rows)
	}
}
