package core

import (
	"crypto/ed25519"
	"crypto/rand"
	"encoding/base64"
	"strconv"
	"strings"
	"testing"
	"time"
)

func TestSigningStringShape(t *testing.T) {
	got := SigningString("POST", "/api/v1/heartbeat", "dev", "1732400000", "abc", "windows/amd64", "cfg", "app", "cred")
	lines := strings.Split(got, "\n")
	want := []string{"MESH2", "POST", "/api/v1/heartbeat", "dev", "1732400000", "abc", "windows/amd64", "cfg", "app", "cred"}
	if len(lines) != len(want) {
		t.Fatalf("SigningString() = %q", got)
	}
	for i := range want {
		if lines[i] != want[i] {
			t.Fatalf("line %d = %q, want %q", i, lines[i], want[i])
		}
	}
	if strings.HasSuffix(got, "\n") {
		t.Fatal("the signing text must not end with a newline")
	}
}

func TestCheckTimestamp(t *testing.T) {
	now := time.Unix(1_732_400_000, 0)
	// 窗口两端与越界一秒：区间是闭区间，边界值必须落在里面。
	edge := []struct {
		at   time.Time
		want bool
	}{
		{now.Add(ClockSkew), true},
		{now.Add(ClockSkew + time.Second), false},
		{now.Add(-ClockSkew), true},
		{now.Add(-ClockSkew - time.Second), false},
	}
	for _, tc := range edge {
		raw := strconv.FormatInt(tc.at.Unix(), 10)
		if _, err := CheckTimestamp(raw, now); (err == nil) != tc.want {
			t.Fatalf("CheckTimestamp(%s) error = %v, want ok=%v", raw, err, tc.want)
		}
	}
	cases := []struct {
		raw  string
		want bool
	}{
		{"1732400000", true},
		{"1732400300", true},
		{"1732399700", true},
		{"1732400301", false},
		{"1732399699", false},
		{"", false},
		{"nope", false},
		// 表示范围的极端边界：用区间比较直接排除，不依赖 Duration 差值的饱和行为。
		{"9223372036854775807", false},
		{"-9223372036854775808", false},
		{"99999999999999999999", false},
	}
	for _, tc := range cases {
		if _, err := CheckTimestamp(tc.raw, now); (err == nil) != tc.want {
			t.Fatalf("CheckTimestamp(%q) error = %v, want ok=%v", tc.raw, err, tc.want)
		}
	}
}

func TestVerifySignatureRejectsGarbage(t *testing.T) {
	pub, priv, err := ed25519.GenerateKey(rand.Reader)
	if err != nil {
		t.Fatal(err)
	}
	msg := []byte(SigningString("GET", "/api/config", "dev", "1", "nonce", "linux/amd64", "", "", ""))
	sig := base64.StdEncoding.EncodeToString(ed25519.Sign(priv, msg))
	if err := VerifySignature(base64.StdEncoding.EncodeToString(pub), sig, msg); err != nil {
		t.Fatalf("valid signature rejected: %v", err)
	}
	if err := VerifySignature(base64.StdEncoding.EncodeToString(pub), sig, []byte("other")); err == nil {
		t.Fatal("signature over another message accepted")
	}
	if err := VerifySignature("not-base64", sig, msg); err == nil {
		t.Fatal("invalid pubkey accepted")
	}
	if _, err := ParsePubkey("not-base64"); err == nil {
		t.Fatal("ParsePubkey accepted garbage")
	}
}

// TestParsePubkeyRequiresCanonicalBase64 pins the identity rule: 公钥文本既是
// 签名请求的句柄，也是库里的唯一键。base64 解码忽略换行，所以同一把钥匙存在第二
// 种能解码的写法；只认重编码后与原文相同的那个。
func TestParsePubkeyRequiresCanonicalBase64(t *testing.T) {
	pub, priv, err := ed25519.GenerateKey(rand.Reader)
	if err != nil {
		t.Fatal(err)
	}
	text := base64.StdEncoding.EncodeToString(pub)
	if _, err := ParsePubkey(text); err != nil {
		t.Fatalf("canonical pubkey rejected: %v", err)
	}
	msg := []byte("payload")
	sig := base64.StdEncoding.EncodeToString(ed25519.Sign(priv, msg))
	for _, alias := range []string{text + "\n", text + "\r\n"} {
		if _, err := ParsePubkey(alias); err == nil {
			t.Fatalf("ParsePubkey(%q) accepted a second encoding", alias)
		}
		if err := VerifySignature(alias, sig, msg); err == nil {
			t.Fatalf("VerifySignature(%q) accepted a second encoding", alias)
		}
	}
	if _, err := ParsePubkey(base64.StdEncoding.EncodeToString(pub[:31])); err == nil {
		t.Fatal("ParsePubkey accepted a short key")
	}
}
