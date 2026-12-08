package publish

import (
	"bytes"
	"context"
	"crypto/sha256"
	"encoding/hex"
	"errors"
	"fmt"
	"io"
	"net"
	"net/http"
	"net/netip"
	"syscall"
	"time"

	"mesh-server/signing"
	"mesh-server/text"
)

const (
	// maxReleaseBytes bounds the package downloaded from a slot's URL.
	maxReleaseBytes = 200 << 20

	fetchTimeout      = 60 * time.Second
	fetchDialTimeout  = 10 * time.Second
	maxFetchRedirects = 5

	// launcherVersionMarker 是启动器二进制里编入版本号的前缀：启动器是裸二
	// 进制，没有清单，发布端只能从字节里读它自报的版本，表单不手填。
	launcherVersionMarker = "MESHVERSION:"

	// maxLauncherBytes 只约束启动器这一个文件：它几 MiB，而 maxReleaseBytes
	// 是给客户端包的 200 MiB，拿来做整文件入内存的上界太宽。
	maxLauncherBytes = 32 << 20
)

// NewFetchClient is the client that downloads a published package. It follows a
// bounded number of redirects, uses no proxy, and refuses to connect to an
// address inside the host or the local network: the control plane must not
// become an HTTP client for whatever the admin form is pointed at. allow names
// the prefixes that are reachable on purpose, such as the operator's own file
// server on the mesh.
func NewFetchClient(allow []netip.Prefix) *http.Client {
	dialer := &net.Dialer{Timeout: fetchDialTimeout, Control: dialGuard(allow)}
	return &http.Client{
		Timeout: fetchTimeout,
		Transport: &http.Transport{
			DialContext:           dialer.DialContext,
			TLSHandshakeTimeout:   fetchDialTimeout,
			ResponseHeaderTimeout: fetchTimeout,
			// 摘要必须覆盖客户端真正会下载到的字节。Go 默认加
			// Accept-Encoding: gzip 并透明解压，包服务器若照办，算出来的摘要
			// 就是解压后的内容，客户端按原样下载永远对不上。
			DisableCompression: true,
		},
		CheckRedirect: func(_ *http.Request, via []*http.Request) error {
			if len(via) >= maxFetchRedirects {
				return errors.New(text.Format(text.AppRedirectLimit, maxFetchRedirects))
			}
			return nil
		},
	}
}

// dialGuard rejects a dial whose resolved address is not a public unicast
// address, unless allow names the prefix it falls in. net.Dialer calls it for
// every connection attempt, so a redirect to an internal address is refused as
// well.
func dialGuard(allow []netip.Prefix) func(network, address string, c syscall.RawConn) error {
	return func(_, address string, _ syscall.RawConn) error {
		addrPort, err := netip.ParseAddrPort(address)
		if err != nil {
			return fmt.Errorf("%s：%w", text.Format(text.AppDialAddressInvalid, address), err)
		}
		addr := addrPort.Addr().Unmap()
		if !addr.IsValid() || addr.IsUnspecified() || addr.IsLoopback() || addr.IsPrivate() ||
			addr.IsLinkLocalUnicast() || addr.IsLinkLocalMulticast() || addr.IsMulticast() {
			for _, prefix := range allow {
				if prefix.Contains(addr) {
					return nil
				}
			}
			return errors.New(text.Format(text.AppDialAddressBlocked, addr))
		}
		return nil
	}
}

// openDownload starts the download of rawURL under ctx and rejects a non-200
// answer; the caller closes the body. The declared size is checked before any
// byte is read: discovering the overflow only after the whole body has arrived
// means paying for a download that could never be accepted. A response without
// a Content-Length falls back to the read-time bound.
func openDownload(ctx context.Context, client *http.Client, rawURL string) (io.ReadCloser, int64, error) {
	req, err := http.NewRequestWithContext(ctx, http.MethodGet, rawURL, nil)
	if err != nil {
		return nil, 0, err
	}
	res, err := client.Do(req)
	if err != nil {
		return nil, 0, err
	}
	if res.StatusCode != http.StatusOK {
		_ = res.Body.Close()
		return nil, 0, fmt.Errorf("HTTP %d", res.StatusCode)
	}
	if res.ContentLength > maxReleaseBytes {
		_ = res.Body.Close()
		return nil, 0, errors.New(text.Get(text.AppFileTooLarge))
	}
	return res.Body, res.ContentLength, nil
}

// fetchLauncher downloads a launcher binary and returns the full sha256 of the
// bytes clients will download together with the version the binary declares.
//
// 整个文件入内存：几 MiB 而已，而版本标记的位置没有保证，流式扫描只会换来
// 一个更难读的解析器。
func fetchLauncher(ctx context.Context, client *http.Client, rawURL string) (sha, version string, err error) {
	body, _, err := openDownload(ctx, client, rawURL)
	if err != nil {
		return "", "", err
	}
	defer func() { _ = body.Close() }()
	sum := sha256.New()
	raw, err := io.ReadAll(io.TeeReader(io.LimitReader(body, maxLauncherBytes+1), sum))
	if err != nil {
		return "", "", err
	}
	if len(raw) > maxLauncherBytes {
		return "", "", errors.New(text.Get(text.AppFileTooLarge))
	}
	version = launcherVersion(raw)
	if version == "" {
		return "", "", errors.New(text.Get(text.AppLauncherVersionMissing))
	}
	return hex.EncodeToString(sum.Sum(nil)), version, nil
}

// launcherVersion 取二进制里编入的版本号；没有合法标记时返回空串。
//
// 标记可能出现多次（模板、调试符号），所以逐处找，取第一个能过版本规则的。
func launcherVersion(raw []byte) string {
	marker := []byte(launcherVersionMarker)
	for offset := 0; offset < len(raw); {
		index := bytes.Index(raw[offset:], marker)
		if index < 0 {
			return ""
		}
		rest := raw[offset+index+len(marker):]
		end := 0
		for end < len(rest) && isVersionByte(rest[end]) {
			end++
		}
		if candidate := string(rest[:end]); signing.ValidVersion(candidate) {
			return candidate
		}
		offset += index + len(marker)
	}
	return ""
}

// isVersionByte 是发布版本号允许出现的字符（见 signing.ValidVersion）。
func isVersionByte(b byte) bool {
	return b >= '0' && b <= '9' || b >= 'a' && b <= 'z' || b >= 'A' && b <= 'Z' || b == '.' || b == '_' || b == '-'
}

// fetchClientPackage downloads a client package and returns the full sha256 of
// the bytes clients will download together with the manifest its root
// declares. The body is decompressed only far enough to read the manifest; the
// rest is drained so the digest still covers the whole file.
func fetchClientPackage(ctx context.Context, client *http.Client, rawURL string) (sha string, manifest packageManifest, err error) {
	body, _, err := openDownload(ctx, client, rawURL)
	if err != nil {
		return "", packageManifest{}, err
	}
	defer func() { _ = body.Close() }()
	sum := sha256.New()
	counted := &countingReader{r: io.LimitReader(body, maxReleaseBytes+1)}
	tee := io.TeeReader(counted, sum)
	manifest, err = readPackageManifest(ctx, tee)
	if err != nil {
		return "", packageManifest{}, err
	}
	if _, err := io.Copy(io.Discard, tee); err != nil {
		return "", packageManifest{}, err
	}
	if counted.n > maxReleaseBytes {
		return "", packageManifest{}, errors.New(text.Get(text.AppFileTooLarge))
	}
	return hex.EncodeToString(sum.Sum(nil)), manifest, nil
}

// countingReader counts the bytes read through it, so the caller can enforce
// the size limit after the manifest has been parsed.
type countingReader struct {
	r io.Reader
	n int64
}

func (c *countingReader) Read(p []byte) (int, error) {
	n, err := c.r.Read(p)
	c.n += int64(n)
	return n, err
}
