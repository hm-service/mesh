package app

import (
	"crypto/cipher"
	"crypto/rand"
	"encoding/base64"
	"errors"
	"fmt"

	"filippo.io/edwards25519"
	"golang.org/x/crypto/blake2b"
	"golang.org/x/crypto/chacha20poly1305"
	"golang.org/x/crypto/curve25519"

	"mesh-server/core"
)

// 凭据封装：心跳可能走明文 HTTP——明文只发生在 `server_url` 指向私网或回环时，
// 而私网链路同样不能假定为 TLS——私钥不能以可读形式过网。收件人公钥就是设备注册的那把 Ed25519 公钥，
// 客户端不需要第二份密钥，服务端也不需要多存一个字段。
//
// 信封格式（contract/device-api.md「凭据封装」）：
//
//	ephPub(32) || XChaCha20-Poly1305(key, nonce, 明文)
//
// key 与 nonce 都由临时密钥的 X25519 共享秘密与两把公钥派生：每封信封的密钥
// 都不同，nonce 因此可以固定由公开值导出。标签把封装绑定到这条协议——以后
// 用同一对密钥封别的东西（例如 enrollment token）时换个标签，密文不能互换。
const (
	// sealLabel 是派生密钥时的域分离标签。
	sealLabel = "mesh/credential-sealed/v1"

	// sealPublicKeySize 是 X25519 公钥与 Ed25519 公钥的长度。
	sealPublicKeySize = 32

	// sealNonceSize 是 XChaCha20 的 nonce 长度。
	sealNonceSize = chacha20poly1305.NonceSizeX
)

// ErrSealRecipient 表示收件人公钥不能当 X25519 公钥用：形状不对、不是曲线上的
// 点，或与临时私钥算出的共享秘密是零。前两种是设备记录坏了，第三种是低阶点。
var ErrSealRecipient = errors.New("recipient public key is not usable for sealing")

// curvePrimeLE 是 2^255-19 的小端编码。
var curvePrimeLE = [32]byte{
	0xed, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff,
	0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff,
	0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff,
	0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x7f,
}

// / canonicalFieldElement 报告小端编码是否小于 2^255-19。这是纯字节比较，没有
// / 模运算：用它拒绝「不小于 p 的 y」，剩下的点有效性交给 edwards25519。
func canonicalFieldElement(le [32]byte) bool {
	if le[31]&0x80 != 0 {
		return false
	}
	for i := 31; i >= 0; i-- {
		switch {
		case le[i] < curvePrimeLE[i]:
			return true
		case le[i] > curvePrimeLE[i]:
			return false
		}
	}
	return false
}

// sealToDevice 把 message 封给设备：只有持有该 Ed25519 公钥对应私钥的一方能解。
// 返回值是信封的 base64（标准字母表、带填充）。
func sealToDevice(pubkeyB64 string, message []byte) (string, error) {
	pub, err := core.ParsePubkey(pubkeyB64)
	if err != nil {
		return "", fmt.Errorf("%w: %v", ErrSealRecipient, err)
	}
	recipient, err := montgomeryPublicKey(pub)
	if err != nil {
		return "", err
	}
	var ephemeral [32]byte
	if _, err := rand.Read(ephemeral[:]); err != nil {
		return "", err
	}
	ephemeralPub, err := curve25519.X25519(ephemeral[:], curve25519.Basepoint)
	if err != nil {
		return "", err
	}
	// X25519 对低阶点返回全零的共享秘密，这里直接报错：拿零当密钥的「加密」
	// 只有 Encrypt-then-MAC 的形状，没有保密性。
	shared, err := curve25519.X25519(ephemeral[:], recipient[:])
	if err != nil {
		return "", fmt.Errorf("%w: %v", ErrSealRecipient, err)
	}
	aead, nonce, err := sealCipher(ephemeralPub, recipient[:], shared)
	if err != nil {
		return "", err
	}
	envelope := make([]byte, 0, sealPublicKeySize+len(message)+aead.Overhead())
	envelope = append(envelope, ephemeralPub...)
	envelope = aead.Seal(envelope, nonce, message, nil)
	return base64.StdEncoding.EncodeToString(envelope), nil
}

// sealCipher 派生出这一封信封的 AEAD 与 nonce。两边各自按同样顺序喂哈希：
// 标签、临时公钥、收件人公钥、共享秘密。
func sealCipher(ephemeralPub, recipient, shared []byte) (cipher.AEAD, []byte, error) {
	digest, err := blake2b.New256(nil)
	if err != nil {
		return nil, nil, err
	}
	digest.Write([]byte(sealLabel))
	digest.Write(ephemeralPub)
	digest.Write(recipient)
	digest.Write(shared)
	aead, err := chacha20poly1305.NewX(digest.Sum(nil))
	if err != nil {
		return nil, nil, err
	}
	// nonce 与 key 一样按 BLAKE2b 的出参长度取：BLAKE2b 把输出长度写进参数块，
	// 取 256 位摘要的前 24 字节与直接算 192 位摘要是两件事。
	nonceHash, err := blake2b.New(sealNonceSize, nil)
	if err != nil {
		return nil, nil, err
	}
	nonceHash.Write(ephemeralPub)
	nonceHash.Write(recipient)
	return aead, nonceHash.Sum(nil), nil
}

// lowOrderProbe 是判低阶点用的固定 X25519 标量。X25519 会把它 clamp 成
// 2^254 的倍数，非零即可——这里只用它是否失败，不用它算出的值。
var lowOrderProbe = [32]byte{1}

// montgomeryPublicKey 把 Ed25519 公钥（压缩的 Edwards y）转成同一把私钥对应的
// X25519 公钥。
//
// 点解码交给 edwards25519。自己按 u = (1+y)/(1-y) 算只能校验 y 的规范性：一个不在
// 曲线上的编码照样算得出一个 u，注册时接受的公钥于是比后续认证、封包能用的范围更宽
// （见审查 F4）。SetBytes 验证编码确实是一个点，BytesMontgomery 做同一件事的库版本。
//
// 最后一步判低阶点：阶 2、4、8 的点是合法曲线点，也有 Montgomery 形式，但 X25519
// 对它们给出全零共享秘密。放过去的话，设备能注册成功、却在每一轮心跳的签发里失败。
func montgomeryPublicKey(compressed core.Pubkey) ([32]byte, error) {
	var out [32]byte
	// 非规范的 y（不小于 p）不是任何点，而 Point.SetBytes 会把这样的编码按模 p
	// 规约成一个点。先自己判一次：最高位是 x 的奇偶，判之前要清掉。
	var le [32]byte
	copy(le[:], compressed[:])
	le[31] &= 0x7f
	if !canonicalFieldElement(le) {
		return out, fmt.Errorf("%w: y is not canonical", ErrSealRecipient)
	}
	point, err := new(edwards25519.Point).SetBytes(compressed[:])
	if err != nil {
		return out, fmt.Errorf("%w: %v", ErrSealRecipient, err)
	}
	// 单位元在 Edwards 上是合法点，但没有 Montgomery 形式（分母为 0）。
	if point.Equal(edwards25519.NewIdentityPoint()) == 1 {
		return out, fmt.Errorf("%w: identity has no montgomery form", ErrSealRecipient)
	}
	u := [32]byte(point.BytesMontgomery())
	if _, err := curve25519.X25519(lowOrderProbe[:], u[:]); err != nil {
		return out, fmt.Errorf("%w: %v", ErrSealRecipient, err)
	}
	return u, nil
}
