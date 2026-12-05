package app

import (
	"bytes"
	"context"
	"crypto/rand"
	"encoding/base64"
	"encoding/json"
	"errors"
	"fmt"
	"os/exec"
	"strconv"
	"strings"
	"time"

	"mesh-server/core"
	"mesh-server/text"
)

// credentialIssuer 是凭据通道：只执行 easytier-cli 并验证固定形状的输出，
// 不解释任何凭据状态。私钥只在签发结果里出现一次：不落库、不写日志。
type credentialIssuer struct {
	cliPath string
	rpcAddr string
}

// credentialCLITimeout 是单次 cli 调用的上限。签发要等种子生成密钥，留够余量。
const credentialCLITimeout = 15 * time.Second

// credentialCLIOutputLimit 是单次 cli 每条输出流各自的上限：答案只有几百字节，
// 超出就是二进制不对，没有理由把它整个读进内存，也没有理由只限 stdout——stderr
// 会跟着错误信息进日志。两条流各留一份，一次调用的内存上限因此是它的两倍。
const credentialCLIOutputLimit = 64 << 10

// credentialCLIPipeWait 是主进程结束（或被杀）之后等待管道关闭的上限。继承了
// 这两条管道的子进程可以让 Wait 一直不返回；没有这个上限，单次签发的总时限就
// 只约束了进程本身，不约束管道与清理。
const credentialCLIPipeWait = 2 * time.Second

// boundedBuffer 只留前 limit 字节，其余丢弃并记下截断；返回值仍报完整长度，
// 子进程不会因为短写而报错。截断必须让调用方看见：一份被剪短的输出与一段真
// 的短回答是两件事。
type boundedBuffer struct {
	buf       bytes.Buffer
	limit     int
	truncated bool
}

func (b *boundedBuffer) Write(p []byte) (int, error) {
	room := b.limit - b.buf.Len()
	switch {
	case room <= 0:
		if len(p) > 0 {
			b.truncated = true
		}
	case len(p) > room:
		b.buf.Write(p[:room])
		b.truncated = true
	default:
		b.buf.Write(p)
	}
	return len(p), nil
}

func (b *boundedBuffer) Bytes() []byte { return b.buf.Bytes() }

// credentialSecretBytes 是凭据私钥的长度：base64 的 32 字节 X25519 私钥
// （contract/device-api.md）。
const credentialSecretBytes = 32

// issuedSecret 是通道层交回的事实：种子签出的原始定长私钥与到期时间。
// 它不携带 id——id 由调用方事先定下并核对，交付对象由生命周期层组装。
type issuedSecret struct {
	secret []byte
	expiry int64
}

// credentialIDMismatch 报告种子的回答不是这次请求的那一张：id 由控制面先定下并落成
// 意图行，回答里的 id 不同，就既不能用来完成意图行，也不能交给客户端。answered 可能
// 对应种子上一张真的凭据：补偿先把它归到本设备名下再撤销，归不上就不动它。
type credentialIDMismatch struct {
	requested string
	answered  string
}

func (e *credentialIDMismatch) Error() string {
	return fmt.Sprintf("签发结果里的凭据 id 是 %q，请求的是 %q", e.answered, e.requested)
}

// strayCredentialID 返回回答里那个与请求不同、形状可用的 id。撤销会把 id 原样放进
// CLI 的参数里：形状不对的值不配当参数，也一定不是种子建的凭据。
func strayCredentialID(err error) string {
	var mismatch *credentialIDMismatch
	if !errors.As(err, &mismatch) || !validCredentialID(mismatch.answered) {
		return ""
	}
	return mismatch.answered
}

// validCredentialID 只认 newCredentialID 生成的 uuid4 形状。
func validCredentialID(id string) bool {
	if len(id) != 36 {
		return false
	}
	for i := 0; i < len(id); i++ {
		switch i {
		case 8, 13, 18, 23:
			if id[i] != '-' {
				return false
			}
		default:
			c := id[i]
			if (c < '0' || c > '9') && (c < 'a' || c > 'f') {
				return false
			}
		}
	}
	return id[14] == '4' && strings.ContainsRune("89ab", rune(id[19]))
}

// issue 让种子签发 id 这张凭据，并核对回答确实属于这次请求。
// credential_id 用 uuid4：种子对同一个 id 是幂等的，续期必须换 id 才会换密钥。
// id 由调用方先定下来并落成意图行，种子那边多出来的凭据才总有本地记录可撤。
//
// 种子的回答是一个整体：id、私钥与到期时间必须与这次请求同源。任何一项对不上都说明
// 种子侧、控制面记录与将要交给客户端的凭据会不同源（CLI 版本变化、异常输出、参数被
// 忽略），那不是可以继续的结果：按失败返回，由调用方走补偿。
func (c *credentialIssuer) issue(ctx context.Context, id string, ttl time.Duration, now time.Time) (issuedSecret, error) {
	out, err := c.run(ctx, "-o", "json", "credential", "generate",
		"--ttl", strconv.Itoa(int(ttl.Seconds())), "--credential-id", id)
	if err != nil {
		return issuedSecret{}, err
	}
	var raw struct {
		ID     string `json:"credential_id"`
		Secret string `json:"credential_secret"`
		Expiry string `json:"expiry_unix"`
	}
	if err := json.Unmarshal(out, &raw); err != nil {
		return issuedSecret{}, fmt.Errorf("%s：%w", text.Get(text.AppCredentialParseFailed), err)
	}
	if raw.ID != id {
		return issuedSecret{}, &credentialIDMismatch{requested: id, answered: raw.ID}
	}
	// 私钥必须是 base64 的 32 字节 X25519 私钥：形状不对的字符串交给客户端只会让
	// 它的 core 起不来，而那时控制面已经把这张凭据记成已签发了。
	secret, err := base64.StdEncoding.DecodeString(strings.TrimSpace(raw.Secret))
	if err != nil || len(secret) != credentialSecretBytes {
		return issuedSecret{}, errors.New(text.Get(text.AppCredentialIncomplete))
	}
	expiry, err := strconv.ParseInt(strings.TrimSpace(raw.Expiry), 10, 64)
	if err != nil {
		return issuedSecret{}, errors.New(text.Get(text.AppCredentialIncomplete))
	}
	// 有效期是请求的一部分：种子被要求签 ttl，回答只能落在这个期限附近。两端时钟
	// 允许 ClockSkew 的偏差；更短、更长或已经过期都不是这次请求的结果。
	want := now.Add(ttl)
	if expiry < want.Add(-core.ClockSkew).Unix() || expiry > want.Add(core.ClockSkew).Unix() {
		return issuedSecret{}, fmt.Errorf("签发结果的有效期 %d 不在请求的 %d 附近（±%s）", expiry, want.Unix(), core.ClockSkew)
	}
	return issuedSecret{secret: secret, expiry: expiry}, nil
}

// revoke 让种子撤掉一张凭据，全网会在几秒内断开使用它的节点。
func (c *credentialIssuer) revoke(ctx context.Context, id string) error {
	if strings.TrimSpace(id) == "" {
		return nil
	}
	_, err := c.run(ctx, "credential", "revoke", id)
	return err
}

// run 执行一次 cli 调用并返回 stdout。错误里带 stderr，但不带参数，
// 免得命令行上的密钥被写进日志。两条输出流各自有界（各 credentialCLIOutputLimit
// 字节），截断状态随错误一起报出来；进程与管道都有时限，失败不会把一次签发拖成
// 没有上限的等待。
func (c *credentialIssuer) run(ctx context.Context, args ...string) ([]byte, error) {
	ctx, cancel := context.WithTimeout(ctx, credentialCLITimeout)
	defer cancel()
	cmd := exec.CommandContext(ctx, c.cliPath, append([]string{"-p", c.rpcAddr}, args...)...)
	stdout := &boundedBuffer{limit: credentialCLIOutputLimit}
	stderr := &boundedBuffer{limit: credentialCLIOutputLimit}
	cmd.Stdout = stdout
	cmd.Stderr = stderr
	// 主进程退出或被杀之后，管道可能还被它拉起的子进程持有：WaitDelay 到点就
	// 关掉管道，Wait 不会跟着那个子进程的寿命走。
	cmd.WaitDelay = credentialCLIPipeWait
	if err := cmd.Run(); err != nil {
		msg := strings.TrimSpace(string(stderr.Bytes()))
		if msg == "" {
			msg = err.Error()
		}
		if stderr.truncated {
			return nil, errors.New(text.Format(text.AppCLIFailedTruncated, msg))
		}
		return nil, errors.New(text.Format(text.AppCLIFailed, msg))
	}
	if stdout.truncated {
		// 剪短的 stdout 解析不出答案，也不是「答案不完整」：说清楚它超了预算。
		return nil, errors.New(text.Format(text.AppCLIOutputTooLarge, credentialCLIOutputLimit))
	}
	return stdout.Bytes(), nil
}

// newCredentialID 生成 uuid4。
func newCredentialID() (string, error) {
	var b [16]byte
	if _, err := rand.Read(b[:]); err != nil {
		return "", err
	}
	b[6] = (b[6] & 0x0f) | 0x40
	b[8] = (b[8] & 0x3f) | 0x80
	return fmt.Sprintf("%x-%x-%x-%x-%x", b[0:4], b[4:6], b[6:8], b[8:10], b[10:16]), nil
}
