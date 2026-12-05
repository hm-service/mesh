package core

import (
	"crypto/ed25519"
	"encoding/base64"
	"errors"
	"fmt"
	"strconv"
	"strings"
	"time"
)

// ClockSkew is the accepted distance between the signed timestamp and server time.
const ClockSkew = 5 * time.Minute

var (
	ErrTimestamp = errors.New("timestamp rejected")
	ErrSignature = errors.New("signature rejected")
)

// SigningString builds the exact text a device signs (contract/device-api.md).
//
// The fields are joined in a fixed order instead of hashing the JSON body: the
// heartbeat carries its own signature, so any body-digest scheme would have to
// strip and re-serialise it on both sides and stay in lockstep forever.
func SigningString(method, path, pubkey, timestamp, nonce, platformID, configHash, appVersion, credentialID string) string {
	return strings.Join([]string{
		"MESH2", method, path, pubkey, timestamp, nonce, platformID, configHash, appVersion, credentialID,
	}, "\n")
}

// CheckTimestamp rejects timestamps outside the allowed window and returns the
// signed moment, which is what the nonce cache must remember the nonce until.
//
// The window is compared as two instants rather than as the absolute value of a
// Duration: a timestamp centuries away is exactly the case Duration.Sub
// saturates on, and an interval comparison answers it without relying on that
// saturation.
func CheckTimestamp(raw string, now time.Time) (time.Time, error) {
	ts, err := strconv.ParseInt(raw, 10, 64)
	if err != nil {
		return time.Time{}, fmt.Errorf("%w: not an integer", ErrTimestamp)
	}
	signedAt := time.Unix(ts, 0)
	if signedAt.Before(now.Add(-ClockSkew)) || signedAt.After(now.Add(ClockSkew)) {
		return time.Time{}, fmt.Errorf("%w: outside %s", ErrTimestamp, ClockSkew)
	}
	return signedAt, nil
}

// Pubkey 是设备的 Ed25519 公钥：32 字节的压缩 Edwards y。用它而不是裸 []byte，
// 是为了让「一把钥匙的字节」与「它的 base64 文本」在类型上分开——解码只发生在
// [ParsePubkey] 一处，其余代码手里的公钥一定已经是 32 字节。
//
// 点是否在曲线上不在这里判断：合法性取决于用途（封装要求能转成 Montgomery 形式），
// 由调用方拿这个值再判一次。
type Pubkey [32]byte

// ParsePubkey 解析 base64 公钥文本，并把它固定成唯一表示。
//
// 规范编码是身份的一部分：公钥文本既是签名请求的句柄，也是库里的唯一键。base64
// 解码会忽略换行与回车，所以「解码能过」不足以证明文本唯一——同一把钥匙的第二
// 种写法会让两张表分别认它一次。
func ParsePubkey(s string) (Pubkey, error) {
	var pk Pubkey
	raw, err := base64.StdEncoding.DecodeString(s)
	if err != nil {
		return pk, fmt.Errorf("pubkey base64: %w", err)
	}
	if len(raw) != ed25519.PublicKeySize {
		return pk, fmt.Errorf("pubkey length %d", len(raw))
	}
	if base64.StdEncoding.EncodeToString(raw) != s {
		return pk, errors.New("pubkey is not canonical base64")
	}
	copy(pk[:], raw)
	return pk, nil
}

// VerifySignature checks signatureB64 over msg with the given base64 pubkey.
func VerifySignature(pubkeyB64, signatureB64 string, msg []byte) error {
	pub, err := ParsePubkey(pubkeyB64)
	if err != nil {
		return fmt.Errorf("%w: %v", ErrSignature, err)
	}
	sig, err := base64.StdEncoding.DecodeString(signatureB64)
	if err != nil {
		return fmt.Errorf("%w: signature base64", ErrSignature)
	}
	if len(sig) != ed25519.SignatureSize {
		return fmt.Errorf("%w: signature length", ErrSignature)
	}
	if !ed25519.Verify(ed25519.PublicKey(pub[:]), msg, sig) {
		return fmt.Errorf("%w: mismatch", ErrSignature)
	}
	return nil
}
