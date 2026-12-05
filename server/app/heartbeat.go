package app

import (
	"context"
	"log/slog"

	"mesh-server/db"
)

// HeartbeatObservation is what one heartbeat reports about the device it runs on:
// the signed business fields, the credential the core has loaded, and the
// request's source address.
type HeartbeatObservation struct {
	Hostname     string
	ConfigHash   string
	AppVersion   string
	Platform     string
	CredentialID string
	IP           string
	// ServicesHash 是设备手上那份服务清单的 hash；空串表示没有清单。
	ServicesHash string
	// Runtime 是这次的运行时观测（JSON 原文）；空串表示这次没报。
	Runtime string
}

// HeartbeatResult is everything one heartbeat resolves to. Every field was
// decided against the same row — the snapshot the observation write produced —
// and nil means "nothing to send".
type HeartbeatResult struct {
	Config     *ConfigDelivery
	Update     *AppUpdateOffer
	Launcher   *LauncherOffer
	Credential *CredentialDelivery
	// Services 只在设备上报的 hash 与当前清单不同时出现；没有清单时不下发。
	Services *ServicesSnapshot
}

// ConfigDelivery is the assignment the device's reported hash does not match.
type ConfigDelivery struct {
	Hash string
	TOML string
}

// AppUpdateOffer is the client package published for the device's platform.
// Every field is filled whenever the offer exists: the client decides from the
// version and the digest whether it already holds these bytes.
type AppUpdateOffer struct {
	Version    string
	AutoUpdate bool
	URL        string
	Notes      string
	SHA256     string
	Signature  string
}

// LauncherOffer is the launcher published for the device's platform.
type LauncherOffer struct {
	Version string
	URL     string
	SHA256  string
	// AutoUpdate 与客户端包同一个来源：设备级覆盖优先，否则跟随发布策略。
	// 启动器没有自己的包级开关，手动时不自动替换、等用户点安装。
	Signature  string
	AutoUpdate bool
}

// Heartbeat is the complete business entry behind POST /api/v1/heartbeat. Under
// the device lock it re-checks that the slot still holds the key the signature was
// verified with, folds the observation into one conditional write, and plans the
// answer (configuration, app update, launcher and credential step) from the row
// that write produced.
//
// 锁与条件写入一起给出共同的一致性边界：换绑、删除或另一次心跳只能落在这次调用
// 之前或之后，看不到「观察已写、响应仍来自旧绑定」的中间态。凭据步骤失败只记
// 日志、不下发：心跳照常回答，下一轮再试。
func (a *App) Heartbeat(ctx context.Context, auth DeviceAuth, beat HeartbeatObservation) (HeartbeatResult, error) {
	unlock, err := a.locks.lock(ctx, auth.PublicID)
	if err != nil {
		return HeartbeatResult{}, err
	}
	defer unlock()
	device, err := a.database.Observe(auth.PublicID, auth.Pubkey, db.Observation{
		Hostname:   beat.Hostname,
		ConfigHash: beat.ConfigHash,
		AppVersion: beat.AppVersion,
		Platform:   beat.Platform,
		IP:         beat.IP,
		Runtime:    beat.Runtime,
	}, a.now().Unix())
	if err != nil {
		return HeartbeatResult{}, err
	}
	release, _, err := a.Release(beat.Platform)
	if err != nil {
		return HeartbeatResult{}, err
	}
	var result HeartbeatResult
	if beat.ConfigHash != device.ConfigHash {
		result.Config = &ConfigDelivery{Hash: device.ConfigHash, TOML: device.ConfigTOML}
	}
	// 服务清单按设备上报的 hash 决定要不要下发：客户端手上有同一份就不重发。
	// 没有清单时 hash 是空串，缺省的 ServicesHash 也是空串，两边相等即不发；
	// 清单被清空时现 hash 是空串、设备报的是旧 hash，于是这次下发空数组。
	if current := a.Services(); current.Hash != beat.ServicesHash {
		result.Services = &current
	}
	// 只有设备上报的版本低于发布版本才算需要更新：设备版本更高（回滚过发布、
	// 手工装过新包）时按 current 处理，不能让它每 30 秒被要求装同一个旧包。
	client := release.Client
	if client != nil && NeedsUpdate(beat.AppVersion, client.Version) {
		// 每次心跳都带完整的一份：「我手上是哪一份」由客户端按版本与摘要自己判，
		// 服务端不持有客户端的内存，也就没有可省的第二种形状。
		result.Update = &AppUpdateOffer{
			Version:    client.Version,
			AutoUpdate: EffectiveAutoUpdate(device.AutoUpdate, client.AutoUpdate),
			URL:        client.URL,
			Notes:      client.Notes,
			SHA256:     client.SHA256,
			Signature:  client.Signature,
		}
	}
	// 启动器不参与签名原文，服务端也就无从比较客户端手里那份，所以只要该平台
	// 配了启动器就每次都带上；客户端自己算本地摘要去比。
	// 启动器跟着同一套发布策略走：该平台没有客户端包时按自动处理，与加这个开关
	// 之前的行为一致。
	result.Launcher = launcherOffer(release.Launcher, EffectiveAutoUpdate(device.AutoUpdate, client == nil || client.AutoUpdate))
	issued, err := a.credentialStepLocked(ctx, device, beat.CredentialID)
	if err != nil {
		slog.Error("credential step", "device", device.PublicID, "error", err)
	} else {
		result.Credential = issued
	}
	return result, nil
}

// launcherOffer is the launcher slot as a heartbeat offer; nil when the
// platform has no launcher published, or when the stored row has no digest to
// compare. 签名不会是空的：表上的 CHECK 要求发布行带签名。
func launcherOffer(slot *db.LauncherSlot, autoUpdate bool) *LauncherOffer {
	if slot == nil || slot.SHA256 == "" {
		return nil
	}
	return &LauncherOffer{
		Version:    slot.Version,
		URL:        slot.URL,
		SHA256:     slot.SHA256,
		Signature:  slot.Signature,
		AutoUpdate: autoUpdate,
	}
}
