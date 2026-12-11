package app

import (
	"context"
	"errors"
	"fmt"
	"time"

	"mesh-server/core"
	"mesh-server/db"
	"mesh-server/text"
)

const (
	// MaxDevices caps the number of device slots (contract/device-api.md).
	MaxDevices = 200
	// OnlineWindow derives device status from last_seen_at.
	OnlineWindow = 90 * time.Second
	// MaxNameRunes bounds a device display name.
	MaxNameRunes = 64
	// MaxConfigBytes bounds one device configuration. 请求体上限是 1MiB，而设备
	// 列表要读全部配置来算派生字段：不在这里收口，200 台设备就能让一次列表请求
	// 同时持有 200MiB。配置只有几 KB，64KiB 是留了余量的上限。
	MaxConfigBytes = 64 << 10
)

var (
	// ErrNotFound reports a missing device.
	ErrNotFound = db.ErrNotFound
	// ErrLimit reports that the device slots are exhausted.
	ErrLimit = db.ErrLimit
	// ErrGroupNotFound reports a missing device group.
	ErrGroupNotFound = db.ErrGroupNotFound
	// ErrPubkeyTaken reports a key another slot already claims.
	ErrPubkeyTaken = db.ErrPubkeyTaken
	// ErrPublicKeyInvalid reports a key that cannot be a device identity: not
	// base64 of 32 bytes, or not a point edwards25519 can decode.
	ErrPublicKeyInvalid = errors.New("device public key is not usable")
	// ErrInvalidInput reports a name or configuration that cannot be stored.
	ErrInvalidInput = errors.New("invalid device input")
	// ErrIdentityChanged reports a request whose authenticated identity no longer
	// holds the slot: a rebind landed in between.
	ErrIdentityChanged = db.ErrIdentityChanged
)

// ListDevices returns every device in creation order.
func (a *App) ListDevices() ([]db.Device, error) {
	return a.database.List()
}

// ListGroups returns every device group in display order.
func (a *App) ListGroups() ([]db.Group, error) {
	return a.database.ListGroups()
}

// CreateGroup appends a named group at the end of the group order.
func (a *App) CreateGroup(name string) (db.Group, error) {
	name = trimName(name)
	if name == "" || len([]rune(name)) > MaxNameRunes {
		return db.Group{}, ErrInvalidInput
	}
	return a.database.CreateGroup(name)
}

// UpdateGroup renames and/or moves a group. Nil fields stay unchanged.
func (a *App) UpdateGroup(id int64, name *string, position *int64) (db.Group, error) {
	if name != nil {
		trimmed := trimName(*name)
		if trimmed == "" || len([]rune(trimmed)) > MaxNameRunes {
			return db.Group{}, ErrInvalidInput
		}
		name = &trimmed
	}
	if position != nil && *position < 0 {
		return db.Group{}, ErrInvalidInput
	}
	return a.database.UpdateGroup(id, name, position)
}

// DeleteGroup removes a group; its devices fall back to ungrouped.
func (a *App) DeleteGroup(id int64) error {
	return a.database.DeleteGroup(id)
}

// SetDeviceGroup moves one device to groupID, 0 meaning ungrouped.
func (a *App) SetDeviceGroup(publicID string, groupID int64) error {
	if publicID == "" || groupID < 0 {
		return ErrInvalidInput
	}
	return a.database.SetDeviceGroup(publicID, groupID)
}

// SetDeviceLayout saves the group and position of every dragged device at once.
func (a *App) SetDeviceLayout(items []db.DevicePlacement) error {
	if len(items) == 0 {
		return ErrInvalidInput
	}
	seen := make(map[string]struct{}, len(items))
	for _, item := range items {
		if item.PublicID == "" || item.GroupID < 0 || item.Position < 0 {
			return ErrInvalidInput
		}
		if _, dup := seen[item.PublicID]; dup {
			return ErrInvalidInput
		}
		seen[item.PublicID] = struct{}{}
	}
	return a.database.SetDeviceLayout(items)
}

// DeviceByID returns the device with the internal public id.
func (a *App) DeviceByID(publicID string) (db.Device, bool, error) {
	device, err := a.database.Get(publicID)
	if errors.Is(err, db.ErrNotFound) {
		return db.Device{}, false, nil
	}
	return device, err == nil, err
}

// DeviceByPubkey returns the slot whose key is pubkey. 公钥就是槽位的身份：签名
// 请求除了它没有别的句柄能让控制面找到自己的那一行。
func (a *App) DeviceByPubkey(pubkey string) (db.Device, bool, error) {
	if err := CheckDevicePubkey(pubkey); err != nil {
		return db.Device{}, false, nil
	}
	device, err := a.database.GetByPubkey(pubkey)
	if errors.Is(err, db.ErrNotFound) {
		return db.Device{}, false, nil
	}
	return device, err == nil, err
}

// CheckDevicePubkey reports whether s can be a device identity: base64 of 32
// bytes that edwards25519 can decode. 形状对了但不在曲线上的公钥永远既签不出
// 有效签名也解不开信封，与其让它变成一个永远等不到登记的设备，不如在写入时
// 就拒绝。
func CheckDevicePubkey(s string) error {
	pub, err := core.ParsePubkey(s)
	if err != nil {
		return fmt.Errorf("%w: %v", ErrPublicKeyInvalid, err)
	}
	if _, err := montgomeryPublicKey(pub); err != nil {
		return fmt.Errorf("%w: %v", ErrPublicKeyInvalid, err)
	}
	return nil
}

// CreateDevice stores a new slot bound to pubkey. 配置原样落库：控制面不解释、
// 不填充、不校验它的内容。槽位在设备第一次心跳之前就是 offline，而它的钥匙从
// 这一刻起已经确定——没有可传递的注册令牌。
func (a *App) CreateDevice(ctx context.Context, name, configTOML, pubkey string) (db.Device, error) {
	name = trimName(name)
	if name == "" || len([]rune(name)) > MaxNameRunes {
		return db.Device{}, ErrInvalidInput
	}
	if isBlank(configTOML) || len(configTOML) > MaxConfigBytes {
		return db.Device{}, ErrInvalidInput
	}
	if err := CheckDevicePubkey(pubkey); err != nil {
		return db.Device{}, err
	}
	id, err := a.newDeviceID()
	if err != nil {
		return db.Device{}, err
	}
	now := a.now()
	device := db.Device{
		PublicID:   id,
		Name:       name,
		Pubkey:     pubkey,
		ConfigTOML: configTOML,
		ConfigHash: core.Hash(configTOML),
		CreatedAt:  now.Unix(),
	}
	// 归属锁把「这把钥匙还没有主人」的判断保持到提交：并发的换钥匙因此不会在
	// 撤销旧凭据之后才发现目标已经被这次创建占走。
	unlockOwnership, err := a.pubkeyOwnership.lock(ctx)
	if err != nil {
		return db.Device{}, err
	}
	defer unlockOwnership()
	if err := a.database.Create(device, MaxDevices); err != nil {
		return db.Device{}, err
	}
	return device, nil
}

// AutoUpdateChoice 是请求里的设备级自动更新三态：「没带」不写这一列，「null」
// 恢复跟随发布包，其余为强制覆盖。见 db.AutoUpdateChoice。
type AutoUpdateChoice = db.AutoUpdateChoice

// UpdateDevice replaces the display name and the assigned configuration.
//
// 配置原样落库：地址写在配置里，控制面不再替它保留或改写，也不判断它与别的
// 设备是否一样——那可能是多网卡、迁移期并存或临时排查时的有意为之。
func (a *App) UpdateDevice(publicID, name, configTOML string, autoUpdate AutoUpdateChoice) (db.Device, error) {
	name = trimName(name)
	if name == "" || len([]rune(name)) > MaxNameRunes {
		return db.Device{}, ErrInvalidInput
	}
	if isBlank(configTOML) || len(configTOML) > MaxConfigBytes {
		return db.Device{}, ErrInvalidInput
	}
	hash := core.Hash(configTOML)
	return a.database.UpdateConfig(publicID, db.DeviceConfig{
		Name:       name,
		ConfigTOML: configTOML,
		ConfigHash: hash,
		AutoUpdate: autoUpdate,
	})
}

// RebindDevice points the slot at another key.
// 换钥匙是「这台机器没了、重装了、私钥文件丢了」的表达：旧钥匙的签名立刻失效，
// 旧身份名下的凭据在种子上一并撤销。撤销失败就不换——否则旧钥匙还能拿着旧凭据
// 连到过期，而槽位已经属于别人。
func (a *App) RebindDevice(ctx context.Context, publicID, pubkey string) (db.Device, error) {
	if err := CheckDevicePubkey(pubkey); err != nil {
		return db.Device{}, err
	}
	// 公钥归属锁先于设备锁，创建与换钥匙因此共用同一个归属边界：目标钥匙在
	// 撤销旧凭据之前确认空闲，并一直保持到新绑定提交。撤销旧凭据是不可逆的外部
	// 动作，不能拿它去试一个可能已被占用的目标。按设备锁仍然负责这台设备自己
	// 的身份与凭据时序。
	unlockOwnership, err := a.pubkeyOwnership.lock(ctx)
	if err != nil {
		return db.Device{}, err
	}
	defer unlockOwnership()
	unlock, err := a.locks.lock(ctx, publicID)
	if err != nil {
		return db.Device{}, err
	}
	defer unlock()
	previous, ok, err := a.DeviceByID(publicID)
	if err != nil {
		return db.Device{}, err
	}
	if !ok {
		return db.Device{}, ErrNotFound
	}
	if previous.Pubkey == pubkey {
		return previous, nil
	}
	// 换钥匙是不可逆的：旧钥匙名下的凭据一旦撤销就回不来。目标钥匙先确认没被
	// 别的槽位占着，再动旧凭据——否则一次普通的管理输入冲突会留下「身份没换，
	// 凭据却已经没了」的中间状态。占用确认在归属锁内完成并保持到提交；数据库
	// 唯一约束仍是并发下的最后一道。
	switch other, err := a.database.GetByPubkey(pubkey); {
	case err == nil:
		if other.PublicID != publicID {
			return db.Device{}, ErrPubkeyTaken
		}
	case errors.Is(err, db.ErrNotFound):
	default:
		return db.Device{}, err
	}
	if err := a.revokeDeviceLocked(ctx, publicID); err != nil {
		return db.Device{}, text.Wrap(text.AppRevokeCredentialsFailed, err)
	}
	// 外部撤销已经发生，绑定在其后提交；中间不持有 SQLite 写事务，也就不在事务里
	// 等种子 CLI。提交失败时（数据库错误，或唯一约束在最后一步挡住）绑定保持原样，
	// 旧钥匙仍持有槽位，只是名下已无凭据：设备下一次心跳会按「上报的 id 不在记录
	// 里」立即补签一张，不需要人工恢复。
	device, err := a.database.Rebind(publicID, pubkey)
	if err != nil {
		return db.Device{}, err
	}
	return device, nil
}

// DeleteDevice removes the slot; its key stops naming anything, so later signed
// requests are answered with 401.
func (a *App) DeleteDevice(ctx context.Context, publicID string) (db.Device, error) {
	unlock, err := a.locks.lock(ctx, publicID)
	if err != nil {
		return db.Device{}, err
	}
	defer unlock()
	// 先撤销凭据再删记录：撤销失败就让删除失败，否则这台设备还能用旧凭据
	// 一直连到过期，而控制面已经没有它的记录了。撤销走调用方的 context：
	// 客户端断开后不该再占着种子逐张等下去。
	if err := a.revokeDeviceLocked(ctx, publicID); err != nil {
		return db.Device{}, text.Wrap(text.AppRevokeCredentialsFailed, err)
	}
	device, err := a.database.Delete(publicID)
	if err != nil {
		return db.Device{}, err
	}
	return device, nil
}

// DeviceAuth is one signed device request that authentication accepted: the slot
// the signature was checked against and the key it was verified with. The API
// layer produces it; every entry point below re-checks the binding under the
// device lock before it reads or writes anything.
type DeviceAuth struct {
	PublicID string
	Pubkey   string
}

// DeviceStatus is derived from last_seen_at.
func DeviceStatus(d db.Device, now time.Time) string {
	if now.Unix()-d.LastSeenAt < int64(OnlineWindow/time.Second) {
		return "online"
	}
	return "offline"
}

// ConfigState reports whether the device already uses the assigned config.
func ConfigState(d db.Device) string {
	if d.LastConfigHash != "" && d.LastConfigHash == d.ConfigHash {
		return "current"
	}
	return "stale"
}

// AppState reports whether the device already runs a build at least as new as
// the one published for its platform (contract/updates.md). With nothing published
// there is nothing to update to, so it counts as current, even for a device that
// has never reported a platform. A device running a newer build than the
// published one counts as current as well: the control plane only ever asks a
// client to upgrade (NeedsUpdate).
func AppState(d db.Device, r db.Release) string {
	if r.Client != nil && NeedsUpdate(d.LastAppVersion, r.Client.Version) {
		return "stale"
	}
	return "current"
}

// newDeviceID returns an unused short id. The space is small on purpose: the id is
// a display handle, not an identity — that is the public key.
func (a *App) newDeviceID() (string, error) {
	for range 8 {
		raw, err := core.RandomHex(3)
		if err != nil {
			return "", err
		}
		id := "d_" + raw
		if _, found, err := a.DeviceByID(id); err != nil {
			return "", err
		} else if !found {
			return id, nil
		}
	}
	return "", fmt.Errorf("device id collision")
}
