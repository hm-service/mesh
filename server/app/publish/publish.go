// Package publish turns a release artifact address into the facts a release row
// stores: the version the artifact declares and the digest of the bytes clients
// will download.
//
// 它只做下载与校验，不写库：入参是「在哪里、谁签的」，出参是「哪一版、什么
// 摘要」。落库由 app.Publish 在下载全部成功之后用一次事务完成，所以被拒绝、被
// 取消或中途出错的发布什么都没写。
package publish

import (
	"context"
	"crypto/ed25519"
	"errors"
	"net/http"

	"mesh-server/signing"
	"mesh-server/text"
)

// Request is one slot's publish input: where the artifact is and who signed it.
// The version is never an input: it is read from the artifact itself.
type Request struct {
	URL       string
	Signature string
}

// Artifact is what a verified download proves. It carries no database type: the
// caller turns it into a release row, so the verified facts and the stored row
// stay two different things.
type Artifact struct {
	Version string
	SHA256  string
}

// maxConcurrentVerifications is how many artifacts are verified at once. 容器
// 内存上限是 256Mi，而一次验证的峰值就占掉一半：解码器的窗口与内存上限各 32MiB、
// 启动器整文件 32MiB，外加下载缓冲。管理发布是低频操作，串行不牺牲实际能力，而
// 进程的峰值内存因此就是单次验证的上限，不会被几次并发发布叠起来。
const maxConcurrentVerifications = 1

// ErrBusy is what a publish request gets when the verifications in flight already
// hold the whole budget: 请求没有被处理，可以稍后原样重试。
var ErrBusy = errors.New("artifact verification is at capacity")

// Verifier downloads a published artifact and checks the bytes against the
// release signature.
type Verifier struct {
	fetch *http.Client
	key   ed25519.PublicKey
	// slots 是验证的并发额度，容量取自 maxConcurrentVerifications。
	slots chan struct{}
}

// New builds a verifier over one download client and one release public key.
func New(fetch *http.Client, key ed25519.PublicKey) *Verifier {
	return &Verifier{fetch: fetch, key: key, slots: make(chan struct{}, maxConcurrentVerifications)}
}

// Reserve takes the resource budget of one verification and returns the release
// function; ErrBusy means the budget is already taken. 一次发布（两个槽位）只占
// 一份额度：两个槽位不会互相挤掉，资源上限也按「一次请求」算。
func (v *Verifier) Reserve() (release func(), err error) {
	select {
	case v.slots <- struct{}{}:
		return func() { <-v.slots }, nil
	default:
		return nil, ErrBusy
	}
}

// Client verifies one client package: a tar.zst whose root carries version.json.
// The version and the digest come from the bytes downloaded here, never from the
// request.
func (v *Verifier) Client(ctx context.Context, platform string, in Request) (Artifact, error) {
	if err := validateSlotURL("app", in.URL); err != nil {
		return Artifact{}, err
	}
	// 签名形状先查：缺签名或长度不对的请求根本不可能通过验签，没必要为它把
	// 200 MB 的包先拉一遍。
	if err := checkReleaseSignatureShape(signing.SlotClient, in.Signature); err != nil {
		return Artifact{}, err
	}
	sha, manifest, err := fetchClientPackage(ctx, v.fetch, in.URL)
	if err != nil {
		return Artifact{}, errors.New(text.Format(text.AppClientFileUnreadable, err))
	}
	// 清单合法域只有 signing 一份：槽位、版本、平台、文件名、摘要与必需文件
	// 都在 ValidateManifest 里，发布路径不再自带一套字段检查。
	if err := signing.ValidateManifest(manifest.Slot, manifest.Platform, manifest.Version, manifest.Files); err != nil {
		return Artifact{}, errors.New(text.Format(text.AppPackageManifestInvalid, manifestName, err))
	}
	// 合法不等于它是这一份：槽位与平台还要与本次发布一致，否则控制面会把
	// 另一台机器的版本当成这个平台的版本存下去。
	if manifest.Slot != signing.SlotClient || manifest.Platform != platform {
		return Artifact{}, errors.New(text.Format(text.AppPackageManifestMismatch,
			manifestName, manifest.Slot, manifest.Platform, signing.SlotClient, platform))
	}
	// 内层签名：外层签的是「这些字节来自发布方」，清单签的是「这个文件集合来自
	// 发布方」。启动器装之前验的就是这一份，控制面不验就等于把必然被拒的包推到
	// 每台设备上。用的是同一把公钥、另一段签名原文（MESH4）。
	if !signing.VerifyManifest(v.key, manifest.Slot, manifest.Platform, manifest.Version, manifest.Files, manifest.Signature) {
		return Artifact{}, errors.New(text.Format(text.AppPackageManifestUnsigned, manifestName))
	}
	// 验签放在摘要算完之后：签名覆盖的是服务端刚下载到的那些字节的摘要，
	// 而不是管理员在表单里填的那个。包在传输中被换掉时，这里对不上。
	if err := v.verifySignature(signing.SlotClient, platform, manifest.Version, sha, in.Signature); err != nil {
		return Artifact{}, err
	}
	return Artifact{Version: manifest.Version, SHA256: sha}, nil
}

// Launcher verifies one launcher binary. The version is not an input either:
// the launcher is a bare binary whose bytes carry it, so the request only says
// where it is and who signed it.
func (v *Verifier) Launcher(ctx context.Context, platform string, in Request) (Artifact, error) {
	if err := validateSlotURL("launcher", in.URL); err != nil {
		return Artifact{}, err
	}
	if err := checkReleaseSignatureShape(signing.SlotLauncher, in.Signature); err != nil {
		return Artifact{}, err
	}
	sha, version, err := fetchLauncher(ctx, v.fetch, in.URL)
	if err != nil {
		return Artifact{}, errors.New(text.Format(text.AppLauncherFileUnreadable, err))
	}
	if err := v.verifySignature(signing.SlotLauncher, platform, version, sha, in.Signature); err != nil {
		return Artifact{}, err
	}
	return Artifact{Version: version, SHA256: sha}, nil
}
