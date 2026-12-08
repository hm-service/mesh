package db

import (
	"database/sql"
	"errors"
	"fmt"
)

// 凭据的三个状态。
const (
	// CredentialPending 是意图行：本地先定了 id，种子那边还没签完。expires_at 记的是
	// 这条意图的寿命，过了它就是「补偿也没撤掉」的残留。
	CredentialPending = "pending"
	// CredentialIssued 是种子签好了的凭据。expires_at 是它真正的到期时间。
	CredentialIssued = "issued"
	// CredentialRevoking 是撤销意图：它在外部撤销之前落下，之后这一行不再交付、
	// 不再当作最新一张。种子已确认撤销而本地删除失败时，记录停在这里，下一次
	// 撤销与删除都会重试它——「外部已失效」这个事实因此会写进下一次决策。
	CredentialRevoking = "revoking"
)

// Credential 是一张签发出去的凭据。私钥不在这里：它只在签发响应里出现一次。
type Credential struct {
	ID             int64  // 自增主键，与业务无关
	CredentialID   string // 种子上的标识（uuid4）
	DevicePublicID string
	State          string // [CredentialPending]、[CredentialIssued] 或 [CredentialRevoking]
	ExpiresAt      int64  // 意图行是它自己的寿命，已签发行是凭据的到期时间
	CreatedAt      int64
}

// ErrCredentialNotFound reports a missing credential row.
var ErrCredentialNotFound = errors.New("credential not found")

const credentialColumns = "id, credential_id, device_public_id, state, expires_at, created_at"

// BeginCredential records the intent to issue one credential: the seed-side id
// is chosen before the seed is asked, so a credential the seed creates is always
// described by a local row and can be revoked by id even when the issue never
// finishes. The row is pending until FinishCredential writes the real expiry; the
// expiry passed here is only how long the intent itself stays worth retrying.
func (d *DB) BeginCredential(credentialID, devicePublicID string, createdAt, expiresAt int64) error {
	_, err := d.conn.Exec(
		"INSERT INTO credential (credential_id, device_public_id, state, expires_at, created_at) VALUES (?,?,?,?,?)",
		credentialID, devicePublicID, CredentialPending, expiresAt, createdAt,
	)
	if err != nil {
		return fmt.Errorf("begin credential: %w", err)
	}
	return nil
}

// FinishCredential stamps the real expiry of a credential whose intent row is
// still there and flips it to issued. ErrCredentialNotFound means the row was
// revoked or deleted in between: the caller must not hand out the secret, because
// that credential is gone from the seed's trusted list. Only a pending row is
// finished; an issued one is never re-stamped, so the expiry written here is
// always the one this issuance validated.
func (d *DB) FinishCredential(credentialID string, expiresAt int64) error {
	res, err := d.conn.Exec(
		"UPDATE credential SET state = ?, expires_at = ? WHERE credential_id = ? AND state = ?",
		CredentialIssued, expiresAt, credentialID, CredentialPending,
	)
	if err != nil {
		return fmt.Errorf("finish credential: %w", err)
	}
	rows, err := res.RowsAffected()
	if err != nil {
		return fmt.Errorf("finish credential: %w", err)
	}
	if rows == 0 {
		return ErrCredentialNotFound
	}
	return nil
}

// LatestCredential returns the most recently issued credential of a device.
// Intent rows are handed to no one and a revoking row is already withdrawn, so
// neither is a candidate: eligibility is exactly the issued state.
func (d *DB) LatestCredential(devicePublicID string) (Credential, error) {
	row := d.conn.QueryRow("SELECT "+credentialColumns+" FROM credential WHERE device_public_id = ? AND state = ? ORDER BY id DESC LIMIT 1", devicePublicID, CredentialIssued)
	var c Credential
	err := row.Scan(&c.ID, &c.CredentialID, &c.DevicePublicID, &c.State, &c.ExpiresAt, &c.CreatedAt)
	if errors.Is(err, sql.ErrNoRows) {
		return Credential{}, ErrCredentialNotFound
	}
	if err != nil {
		return Credential{}, fmt.Errorf("load credential: %w", err)
	}
	return c, nil
}

// ListCredentials returns every row of a device, newest first, intent rows
// included: revocation works by id and an intent row may still name a credential
// the seed created.
func (d *DB) ListCredentials(devicePublicID string) ([]Credential, error) {
	rows, err := d.conn.Query("SELECT "+credentialColumns+" FROM credential WHERE device_public_id = ? ORDER BY id DESC", devicePublicID)
	if err != nil {
		return nil, fmt.Errorf("list credentials: %w", err)
	}
	defer func() { _ = rows.Close() }()
	var out []Credential
	for rows.Next() {
		var c Credential
		if err := rows.Scan(&c.ID, &c.CredentialID, &c.DevicePublicID, &c.State, &c.ExpiresAt, &c.CreatedAt); err != nil {
			return nil, fmt.Errorf("scan credential: %w", err)
		}
		out = append(out, c)
	}
	return out, rows.Err()
}

// MarkCredentialRevoking records that this row must not be used again, before the
// seed is asked to revoke it. Writing it first is what makes a half-finished
// revocation recoverable: a row that is left behind because the delete failed is
// still marked, so the next decision neither delivers it nor counts it as the
// device's credential. A row that is already marked is left alone.
func (d *DB) MarkCredentialRevoking(devicePublicID, credentialID string) error {
	if _, err := d.conn.Exec(
		"UPDATE credential SET state = ? WHERE credential_id = ? AND device_public_id = ? AND state <> ?",
		CredentialRevoking, credentialID, devicePublicID, CredentialRevoking,
	); err != nil {
		return fmt.Errorf("mark credential revoking: %w", err)
	}
	return nil
}

// DeleteCredential removes one credential row of this device. The device id is
// part of the key on purpose: an id that came from outside the device's own
// records must never delete another device's row.
func (d *DB) DeleteCredential(devicePublicID, credentialID string) error {
	if _, err := d.conn.Exec("DELETE FROM credential WHERE credential_id = ? AND device_public_id = ?", credentialID, devicePublicID); err != nil {
		return fmt.Errorf("delete credential: %w", err)
	}
	return nil
}
