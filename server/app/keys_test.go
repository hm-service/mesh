package app

import (
	"crypto/ed25519"
	"crypto/rand"
	"encoding/base64"
	"testing"

	"mesh-server/db"
	"mesh-server/internal/fakecli"
)

// testKeypair 生成一对真实的 Ed25519 密钥，返回 base64 公钥与私钥。
//
// 槽位从创建起就认一把钥匙，而签发要把凭据封给设备公钥：Edwards → X25519 那
// 一步会拒绝形状不对的值，所以需要走到心跳与签发的用例必须有一把真钥匙。
func testKeypair(t *testing.T) (string, ed25519.PrivateKey) {
	t.Helper()
	pub, priv, err := ed25519.GenerateKey(rand.Reader)
	if err != nil {
		t.Fatalf("generate key: %v", err)
	}
	return base64.StdEncoding.EncodeToString(pub), priv
}

// createTestDeviceKeyed creates a slot and returns the private key of its
// identity: 解开一次下发携带的信封、核对里面的私钥需要设备那一侧。
func createTestDeviceKeyed(t *testing.T, a *App, name, toml string) (db.Device, ed25519.PrivateKey) {
	t.Helper()
	pubkey, priv := testKeypair(t)
	device, err := a.CreateDevice(t.Context(), name, toml, pubkey)
	if err != nil {
		t.Fatalf("CreateDevice() error: %v", err)
	}
	return device, priv
}

// deliveredSecret 解开一次下发携带的信封，返回种子签出的私钥原文。首次下发与
// 重发都只有 Sealed，测试走与客户端相同的解封路径验证值。
func deliveredSecret(t *testing.T, priv ed25519.PrivateKey, delivery *CredentialDelivery) []byte {
	t.Helper()
	if delivery == nil || delivery.Sealed == "" {
		t.Fatalf("delivery = %+v, want a sealed credential", delivery)
	}
	secret, err := openSealed(ed25519PrivateToX25519(priv), delivery.Sealed)
	if err != nil {
		t.Fatalf("open sealed credential: %v", err)
	}
	return secret
}

// wantSecret 是测试替身为 id 生成的私钥原文。
func wantSecret(t *testing.T, id string) []byte {
	t.Helper()
	raw, err := base64.StdEncoding.DecodeString(fakecli.SecretFor(id))
	if err != nil {
		t.Fatalf("decode the stand-in secret: %v", err)
	}
	return raw
}
