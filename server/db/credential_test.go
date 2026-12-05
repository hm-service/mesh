package db

import (
	"errors"
	"testing"
)

// TestIntentRowIsNotIssued pins the shape the issue path relies on: the row is
// written before the seed is asked, so it exists while no credential has been
// handed out yet. LatestCredential must not offer it as the device's credential;
// revocation must still see it, because the seed may have created it anyway.
func TestIntentRowIsNotIssued(t *testing.T) {
	d := openTemp(t)
	if err := d.BeginCredential("c-1", "d_1", 100, 700); err != nil {
		t.Fatalf("BeginCredential() error: %v", err)
	}
	if _, err := d.LatestCredential("d_1"); !errors.Is(err, ErrCredentialNotFound) {
		t.Fatalf("LatestCredential() with only an intent row = %v, want ErrCredentialNotFound", err)
	}
	rows, err := d.ListCredentials("d_1")
	if err != nil {
		t.Fatalf("ListCredentials() error: %v", err)
	}
	if len(rows) != 1 || rows[0].State != CredentialPending {
		t.Fatalf("rows = %+v, want one pending row", rows)
	}
}

// TestRevokingRowIsNeverOfferedAsTheCredential pins the eligibility rule behind
// the durable revocation intent: 撤销意图落库之后这一行既不是最新一张，也不再被
// 当成可完成的意图行——它只剩「还没删掉」这一个属性。
func TestRevokingRowIsNeverOfferedAsTheCredential(t *testing.T) {
	d := openTemp(t)
	if err := d.BeginCredential("c-1", "d_1", 100, 700); err != nil {
		t.Fatalf("BeginCredential() error: %v", err)
	}
	if err := d.FinishCredential("c-1", 500); err != nil {
		t.Fatalf("FinishCredential() error: %v", err)
	}
	if err := d.MarkCredentialRevoking("d_1", "c-1"); err != nil {
		t.Fatalf("MarkCredentialRevoking() error: %v", err)
	}
	if _, err := d.LatestCredential("d_1"); !errors.Is(err, ErrCredentialNotFound) {
		t.Fatalf("LatestCredential() with a revoking row = %v, want ErrCredentialNotFound", err)
	}
	if err := d.FinishCredential("c-1", 900); !errors.Is(err, ErrCredentialNotFound) {
		t.Fatalf("FinishCredential() on a revoking row = %v, want ErrCredentialNotFound", err)
	}
	// 别的设备拿同一个 id 标记，不动这一行：撤销与删除都按设备归属。
	if err := d.MarkCredentialRevoking("d_2", "c-1"); err != nil {
		t.Fatalf("MarkCredentialRevoking() with another device: %v", err)
	}
	rows, err := d.ListCredentials("d_1")
	if err != nil {
		t.Fatalf("ListCredentials() error: %v", err)
	}
	if len(rows) != 1 || rows[0].State != CredentialRevoking {
		t.Fatalf("rows = %+v, want the row still marked for revocation", rows)
	}
}

// TestDeleteCredentialIsScopedToItsDevice pins the ownership half of deletion: 只有
// 设备 id 与凭据 id 一起才能删掉一行，外部答复里的 id 删不动别的设备。
func TestDeleteCredentialIsScopedToItsDevice(t *testing.T) {
	d := openTemp(t)
	if err := d.BeginCredential("c-1", "d_1", 100, 700); err != nil {
		t.Fatalf("BeginCredential() error: %v", err)
	}
	if err := d.DeleteCredential("d_2", "c-1"); err != nil {
		t.Fatalf("DeleteCredential() of another device: %v", err)
	}
	rows, err := d.ListCredentials("d_1")
	if err != nil {
		t.Fatalf("ListCredentials() error: %v", err)
	}
	if len(rows) != 1 {
		t.Fatalf("rows after a mismatched delete = %+v, want the row kept", rows)
	}
	if err := d.DeleteCredential("d_1", "c-1"); err != nil {
		t.Fatalf("DeleteCredential() error: %v", err)
	}
	if rows, err = d.ListCredentials("d_1"); err != nil || len(rows) != 0 {
		t.Fatalf("rows after the delete = %+v, %v; want none", rows, err)
	}
}

// TestFinishCredentialStampsTheExpiry pins the second half of the issue path.
func TestFinishCredentialStampsTheExpiry(t *testing.T) {
	d := openTemp(t)
	if err := d.BeginCredential("c-1", "d_1", 100, 700); err != nil {
		t.Fatalf("BeginCredential() error: %v", err)
	}
	if err := d.FinishCredential("c-1", 500); err != nil {
		t.Fatalf("FinishCredential() error: %v", err)
	}
	got, err := d.LatestCredential("d_1")
	if err != nil {
		t.Fatalf("LatestCredential() error: %v", err)
	}
	if got.CredentialID != "c-1" || got.ExpiresAt != 500 {
		t.Fatalf("credential = %+v, want c-1 expiring at 500", got)
	}
}

// TestFinishCredentialFinishesAnIntentRowOnce pins the write behind the issue
// path: it stamps the intent row this issuance created and nothing else, so the
// expiry stored is always the one that issuance validated — an already issued row
// is never re-stamped by a second answer.
func TestFinishCredentialFinishesAnIntentRowOnce(t *testing.T) {
	d := openTemp(t)
	if err := d.BeginCredential("c-1", "d_1", 100, 700); err != nil {
		t.Fatalf("BeginCredential() error: %v", err)
	}
	if err := d.FinishCredential("c-1", 500); err != nil {
		t.Fatalf("FinishCredential() error: %v", err)
	}
	if err := d.FinishCredential("c-1", 900); !errors.Is(err, ErrCredentialNotFound) {
		t.Fatalf("FinishCredential() on an issued row = %v, want ErrCredentialNotFound", err)
	}
	got, err := d.LatestCredential("d_1")
	if err != nil {
		t.Fatalf("LatestCredential() error: %v", err)
	}
	if got.ExpiresAt != 500 {
		t.Fatalf("expiry = %d, want the one the first answer wrote", got.ExpiresAt)
	}
}

// TestFinishCredentialRejectsAMissingRow pins that a revocation that landed
// while the seed was signing is not papered over: the caller must not hand out
// the secret of a credential that is already gone from the trusted list.
func TestFinishCredentialRejectsAMissingRow(t *testing.T) {
	d := openTemp(t)
	if err := d.FinishCredential("c-1", 500); !errors.Is(err, ErrCredentialNotFound) {
		t.Fatalf("FinishCredential() = %v, want ErrCredentialNotFound", err)
	}
}
