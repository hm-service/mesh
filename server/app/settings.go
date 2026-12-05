package app

import (
	"context"
	"errors"
	"os"
	"strings"
	"unicode/utf8"

	"mesh-server/app/publish"
	"mesh-server/builtin"
	"mesh-server/db"
	"mesh-server/signing"
	"mesh-server/text"
)

// maxAppNotesRunes bounds the operator's notes on a client slot. It is an input
// rule, not a verification one: notes never reach a package.
const maxAppNotesRunes = 2000

// ValidationError is a rejected admin input carrying the text the page shows.
type ValidationError struct {
	Message string
}

func (e *ValidationError) Error() string { return e.Message }

// invalid 记下一条已经渲染好的拒绝说明：文案由 text 给出，这里不再格式化。
func invalid(message string) error {
	return &ValidationError{Message: message}
}

// 模板存储：单个文件的读取、恢复内置与原子更新。模板不是发布工件，和
// Publish 没有共同的提交点。

// TemplateTOML is the EasyTier configuration new devices start from.
// DATA_DIR/peer.default.toml is the single source of truth; the embedded copy
// only covers a missing or blank file. 文件存在却读不出来是另一种情况：那时回退
// 内置模板会让控制台显示一份并非存储内容的东西，一保存就把原文件覆盖掉。
func (a *App) TemplateTOML() (string, error) {
	raw, err := os.ReadFile(a.templatePath())
	if errors.Is(err, os.ErrNotExist) {
		return builtin.DefaultTemplate(), nil
	}
	if err != nil {
		return "", err
	}
	if strings.TrimSpace(string(raw)) == "" {
		return builtin.DefaultTemplate(), nil
	}
	return string(raw), nil
}

// SetTemplate stores the default configuration template: non-blank content is
// written to DATA_DIR/peer.default.toml atomically (0600, tmp+rename), blank
// content deletes it and falls back to the embedded template. 空白等于「没有自
// 定义模板」：文件缺失本来就是 TemplateTOML 的回退条件，这样两条路径只有一种
// 表示（contract/admin-api.md）。
func (a *App) SetTemplate(toml string) error {
	if isBlank(toml) {
		if err := os.Remove(a.templatePath()); err != nil && !errors.Is(err, os.ErrNotExist) {
			return err
		}
		return nil
	}
	staged, err := stageFile(a.templatePath(), []byte(toml))
	if err != nil {
		return err
	}
	defer staged.Abort()
	return staged.Commit()
}

// Releases returns every published platform.
func (a *App) Releases() ([]db.Release, error) {
	return a.database.Releases()
}

// Release returns the slots published for platform; found is false when that
// platform has nothing published.
func (a *App) Release(platform string) (db.Release, bool, error) {
	return a.database.Release(platform)
}

// 发布业务层：一次请求只收集输入，校验与下载交给 publish.Verifier，最后通过一次
// db.PublishSlots 事务提交。工件怎么下、怎么验都在 publish 包里，这里不碰字节。

// ClientPackage is one client package publish request: where clients download
// it from and the policy attached to it. The version is not an input: it is
// read from the version.json manifest inside the package, which is the only
// place a build states its own version (AGENTS.md「bin/version.json」).
type ClientPackage struct {
	URL string
	// Signature is the Ed25519 signature over ReleaseSigningString printed by
	// the offline release key. It is an input, not something the control plane
	// produces: a server-side signature would only prove the server signed its
	// own download.
	Signature  string
	Notes      string
	AutoUpdate bool
}

// LauncherPackage is one launcher slot publish request. The version is not an
// input either: the launcher is a bare binary whose bytes carry the version, so
// the request only says where it is and who signed it.
type LauncherPackage struct {
	URL       string
	Signature string
}

// PublishInput is one admin publish request: zero or more slots of one platform.
// 默认模板不在这里：它有自己的路由与存储（SetTemplate），发布与它没有共同的
// 提交点，也不需要。
type PublishInput struct {
	Platform string
	Client   *ClientPackage
	Launcher *LauncherPackage
}

// Publish verifies one admin publish request under the request's lifetime and
// stores the verified slots. Every slot is downloaded and checked first, so a
// rejected or cancelled request has written nothing; both slots then land in one
// SQLite transaction that also follows the request, so a request that publishes
// both of them never leaves one behind on failure. 同一时刻只验一份工件，超限按
// 可重试的容量状态拒绝（publish.ErrBusy）。
func (a *App) Publish(ctx context.Context, in PublishInput) error {
	if in.Client == nil && in.Launcher == nil {
		return nil
	}
	// 平台是这次发布的共同前提，有发布输入时只判一次。
	if !signing.ValidPlatform(in.Platform) {
		return invalid(text.Get(text.AppPlatformInvalid))
	}
	// 验证的资源额度按请求算：两个槽位共用同一份，超限按可重试的容量状态返回。
	// 排队没有用——等待中的请求仍然占着管理面的并发槽位，而它等的就是内存。
	release, err := a.publisher.Reserve()
	if err != nil {
		return err
	}
	defer release()
	var (
		client   *db.ClientSlot
		launcher *db.LauncherSlot
	)
	if in.Client != nil {
		url := strings.TrimSpace(in.Client.URL)
		signature := strings.TrimSpace(in.Client.Signature)
		notes := strings.TrimSpace(in.Client.Notes)
		if utf8.RuneCountInString(notes) > maxAppNotesRunes {
			return invalid(text.Format(text.AppNotesTooLong, maxAppNotesRunes))
		}
		verified, err := a.publisher.Client(ctx, in.Platform, publish.Request{URL: url, Signature: signature})
		if err != nil {
			// 请求已经取消时，下载失败不是输入不合法，原样交回取消原因。
			if ctxErr := ctx.Err(); ctxErr != nil {
				return ctxErr
			}
			return invalid(err.Error())
		}
		client = &db.ClientSlot{
			URL:        url,
			Signature:  signature,
			Notes:      notes,
			AutoUpdate: in.Client.AutoUpdate,
			Version:    verified.Version,
			SHA256:     verified.SHA256,
		}
	}
	if in.Launcher != nil {
		url := strings.TrimSpace(in.Launcher.URL)
		signature := strings.TrimSpace(in.Launcher.Signature)
		verified, err := a.publisher.Launcher(ctx, in.Platform, publish.Request{URL: url, Signature: signature})
		if err != nil {
			if ctxErr := ctx.Err(); ctxErr != nil {
				return ctxErr
			}
			return invalid(err.Error())
		}
		launcher = &db.LauncherSlot{
			URL:       url,
			Signature: signature,
			Version:   verified.Version,
			SHA256:    verified.SHA256,
		}
	}
	// 提交也在请求生命周期之内：事务的取得与每条写入都跟着 ctx，取消的请求不落库；
	// 已经返回的提交才是生效边界。
	return a.database.PublishSlots(ctx, in.Platform, client, launcher)
}

// ClearRelease removes every slot published for platform.
func (a *App) ClearRelease(platform string) error {
	if !signing.ValidPlatform(platform) {
		return invalid(text.Get(text.AppPlatformInvalid))
	}
	return a.database.DeleteRelease(platform)
}

// ClearLauncher removes only the launcher slot published for platform.
func (a *App) ClearLauncher(platform string) error {
	if !signing.ValidPlatform(platform) {
		return invalid(text.Get(text.AppPlatformInvalid))
	}
	return a.database.ClearLauncher(platform)
}
