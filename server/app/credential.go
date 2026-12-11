package app

import (
	"context"
	"errors"
	"fmt"
	"time"

	"mesh-server/db"
	"mesh-server/text"
)

// 凭据有效期与续期窗口：剩余不足 RenewBefore 时签发下一张，旧的自然过期。
const (
	CredentialTTL         = 30 * 24 * time.Hour
	CredentialRenewBefore = 7 * 24 * time.Hour
)

// CredentialNoneCooldown 是报 none 时的签发冷却：同一设备距最近一条凭据的
// 创建时间不足这么久就不再签发。正常恢复（重装、本地凭据丢失）第一轮就拿到
// 凭据；冷却只挡异常——并发心跳、credential.json 一直写不进去时，30 秒一轮
// 会无限续签。5 分钟把最坏情况压到几百张/天，恢复后最多等 5 分钟。
const CredentialNoneCooldown = 5 * time.Minute

// credentialRevokeTimeout 是一批撤销的总上限：凭据张数没有上限，逐张串行等
// 种子的时间不能跟着设备走。
const credentialRevokeTimeout = 30 * time.Second

// credentialIntentTTL 是意图行的存活时间。一次签发事务是秒级的：写意图行、等种子、
// 封包、补到期时间，任何一步失败都立刻补偿。超过这个时间仍是 pending 的行只能是
// 「补偿也没撤掉」的残留，按 expires_at 判它失效即可——那个字段对意图行就是寿命。
const credentialIntentTTL = 10 * time.Minute

// credentialBudget 是一台设备能同时留下的凭据行数，意图行与已签发行一起计数。
// 稳定态只有一行（设备确认之后其余全撤），对一台永远确认不了的设备却是每 5 分钟
// 一张、只增不减；攒到删除设备时要逐张撤销，越积越难完成。新增一行之前总行数
// 必须降到 credentialBudget-1，给即将写入的意图行留位；降不下来就拒绝签发。
//
// 降到余量以下只能动「已经失效」或「设备报了没在用」的行：一台没有设备侧报告的
// 设备（管理端轮换）名下未过期的已签发行可能正被使用，宁可拒绝新增也不撤销它。
const credentialBudget = 5

// ErrCredentialChannelUnconfigured 表示这台控制面没有配置签发通道（ET_CLI
// 为空），既签不出也撤不掉凭据。
var ErrCredentialChannelUnconfigured = errors.New("credential channel is not configured")

// ErrFormalNode 表示这台设备是正式节点：它用 network_secret 认证，凭据对它
// 没有意义。签了也永远用不上，只在种子的可信列表里留一张没人持有的凭据。
var ErrFormalNode = errors.New("device is a formal node")

// ErrCredentialBudget 表示设备的凭据记录已经占满上限，剩下的又都不能安全清理：
// 最新一张、设备正在用的那张、未到期的意图行，以及没有设备侧证据说明已失效的
// 旧签发都必须留着。等意图行到期、旧凭据到期或设备确认之后再签。
var ErrCredentialBudget = errors.New("credential budget is full")

// CredentialConfigured 报告这台控制面是否配了签发通道。
func (a *App) CredentialConfigured() bool { return a.credential != nil }

// CredentialNone 是客户端上报「本地没有凭据」的值（contract/device-api.md）。
const CredentialNone = "none"

// IssueCredential 给设备签发一张凭据，记下 id 与到期时间，返回这一次的交付对象。
// 响应只能用返回值里的 id：回头再查一次库在并发签发时会把一张凭据的密文配到另一张
// 的 id 上。
func (a *App) IssueCredential(ctx context.Context, publicID string) (CredentialDelivery, error) {
	if a.credential == nil {
		return CredentialDelivery{}, ErrCredentialChannelUnconfigured
	}
	unlock, err := a.locks.lock(ctx, publicID)
	if err != nil {
		return CredentialDelivery{}, err
	}
	defer unlock()
	device, ok, err := a.DeviceByID(publicID)
	if err != nil {
		return CredentialDelivery{}, err
	}
	if !ok {
		return CredentialDelivery{}, ErrNotFound
	}
	state, err := a.loadCredentialState(publicID)
	if err != nil {
		return CredentialDelivery{}, err
	}
	// 管理端轮换没有设备侧报告：哪一张正被使用不知道，因此不动未过期的已签发行。
	return a.issueLocked(ctx, device, &state, credentialUse{})
}

// credentialState 是设备锁内一次读到的完整凭据快照。确认、重发与签发的判断都基于
// 它，不再回头查最新一张或单条记录。
type credentialState struct {
	rows []db.Credential // 新→旧
	// latest 是最新一张已签发；nil 表示这台设备还没有签发过的凭据。
	latest *db.Credential
	// reportedExists 是设备上报的 id 是否还在记录里：不在就是已经被撤销或删除。
	reportedExists bool
}

// loadCredentialState 读出设备的全部凭据记录，并指出最新一张已签发的。
func (a *App) loadCredentialState(publicID string) (credentialState, error) {
	rows, err := a.database.ListCredentials(publicID)
	if err != nil {
		return credentialState{}, err
	}
	state := credentialState{rows: rows}
	for i := range rows {
		if rows[i].State == db.CredentialIssued {
			state.latest = &rows[i]
			break
		}
	}
	return state, nil
}

// contains 报告某个种子侧 id 是否还是一条有效记录。待撤销的行不算：那张凭据的
// 生命周期已经结束，设备还报着它只说明它手上那张种子已经不认。
func (s *credentialState) contains(credentialID string) bool {
	for _, row := range s.rows {
		if row.CredentialID == credentialID && row.State != db.CredentialRevoking {
			return true
		}
	}
	return false
}

// remove 从快照里去掉记录确实已经不在库里的行，让后续的预算计算与真实状态一致。
func (s *credentialState) remove(ids credentialIDs) {
	if len(ids) == 0 {
		return
	}
	kept := make([]db.Credential, 0, len(s.rows))
	for _, row := range s.rows {
		if !ids.has(row.CredentialID) {
			kept = append(kept, row)
		}
	}
	s.rows = kept
}

// credentialIDs 是一组种子侧的凭据 id。
type credentialIDs map[string]struct{}

func (ids credentialIDs) has(id string) bool {
	_, ok := ids[id]
	return ok
}

// credentialUse 是这次签发对「设备正在用哪张」的已知事实。心跳报上的 id 就是证据，
// none 也算——设备声明手上没有凭据；管理端轮换没有设备侧报告，只有记录本身。
type credentialUse struct {
	// keep 是设备正在用的那张；没有或不知道时为空。
	keep string
	// known 表示这份事实来自设备报告：keep 之外的行，设备都没有在用。
	known bool
}

// credentialTargets 从锁内快照算出这次要撤销的记录。撤销目标分两类：
//
//   - 已经失效的：待撤销的行、过了寿命的意图行、已经到期的旧签发。它们既不交付
//     也不占预算，撤销只是把种子那边清掉。
//   - 为腾出行数不得不放弃的旧签发：只有设备报了没在用的那些才可能进这一类，
//     而且只取够用的数量、从最旧的开始。
//
// 保留的就是剩下的全部：最新一张、设备正在用的那张、未到期的意图行（它可能指着
// 种子上还没撤掉的凭据，删掉记录就丢了撤销依据），以及没有证据说明已失效的旧签发。
// 新增一行之前总行数必须降到 credentialBudget-1；连腾出余量都要撤销一条可能还在
// 用的凭据时 ok=false，调用方拒绝新增。
func credentialTargets(rows []db.Credential, use credentialUse, now int64) (targets []db.Credential, ok bool) {
	latest := ""
	for _, row := range rows {
		if row.State == db.CredentialIssued {
			latest = row.CredentialID
			break
		}
	}
	// droppable 是从旧到新的「可以撤销、但撤销会结束一条可能还有效的凭据」。
	var (
		droppable []db.Credential
		retained  int
	)
	for i := len(rows) - 1; i >= 0; i-- {
		row := rows[i]
		switch {
		case row.State == db.CredentialRevoking:
			targets = append(targets, row)
		case row.State == db.CredentialPending && row.ExpiresAt > now:
			retained++
		case row.CredentialID == latest || row.CredentialID == use.keep:
			retained++
		case row.ExpiresAt <= now:
			targets = append(targets, row)
		case use.known:
			droppable = append(droppable, row)
		default:
			// 没有设备侧证据：它可能正是设备手上那张，留着。
			retained++
		}
	}
	need := retained + len(droppable) - (credentialBudget - 1)
	if need < 0 {
		need = 0
	}
	if need > len(droppable) {
		return targets, false
	}
	return append(targets, droppable[:need]...), true
}

// cleanupForIssueLocked 执行快照算出的清理，成功返回时总行数已经给新增留好位。
// 任何一条撤销或删除失败都拒绝新增：失败的行仍占预算且还要再撤，继续签只会让
// 下一次删除更难完成。
func (a *App) cleanupForIssueLocked(ctx context.Context, device db.Device, state *credentialState, use credentialUse, now int64) error {
	targets, ok := credentialTargets(state.rows, use, now)
	if !ok {
		return ErrCredentialBudget
	}
	if len(targets) == 0 {
		return nil
	}
	ids := make([]string, 0, len(targets))
	for _, row := range targets {
		ids = append(ids, row.CredentialID)
	}
	done, err := a.revokeCredentials(ctx, device.PublicID, ids)
	state.remove(done)
	return err
}

// issueLocked 签发一张凭据，调用方必须持有该设备的锁，并传入同一把锁内读到的
// 快照。顺序是「先清账、再记意图、最后补到期时间」：种子那边多出来的凭据总有
// 本地记录，删除、换绑、确认都能按 id 撤掉；种子成功而落库失败也不再留下一张
// 谁都不知道的凭据。
func (a *App) issueLocked(ctx context.Context, device db.Device, state *credentialState, use credentialUse) (CredentialDelivery, error) {
	// 正式节点用 network_secret 认证，凭据对它没有意义。配置读不出来时按错误停下：
	// 当成凭据节点会签出一张它用不上的凭据，还把它记成凭据身份。判据与控制台
	// 显示共用 ConfigFactsOf。
	facts, err := ConfigFactsOf(device.ConfigTOML)
	if err != nil {
		return CredentialDelivery{}, text.Wrap(text.AppConfigUnreadable, err)
	}
	if facts.Identity == IdentityFormal {
		return CredentialDelivery{}, ErrFormalNode
	}
	now := a.now()
	// 先把残留清掉再签：清不掉就不签。一台确认不了的设备不该靠「继续签」把行数
	// 越堆越高，那会让下一次删除变成一串撤不掉的 id。
	if err := a.cleanupForIssueLocked(ctx, device, state, use, now.Unix()); err != nil {
		return CredentialDelivery{}, err
	}
	id, err := newCredentialID()
	if err != nil {
		return CredentialDelivery{}, err
	}
	// 意图行自己也有寿命：过了 credentialIntentTTL 还没签完，它只剩「该撤销」这一个用途。
	if err := a.database.BeginCredential(id, device.PublicID, now.Unix(), now.Add(credentialIntentTTL).Unix()); err != nil {
		return CredentialDelivery{}, err
	}
	issued, err := a.credential.issue(ctx, id, CredentialTTL, now)
	if err != nil {
		// 种子可能已经建了这张（超时，或者连接断在应答回来之前）。ID 与请求不一致
		// 时那张建在回答的 id 下，一并撤掉，否则补偿够不着它。撤销对种子不认识的
		// id 也返回成功，所以这一步是幂等的。撤不掉就把意图行留着——删除设备或下次
		// 收敛时会再按 id 撤一次。
		if cleanupErr := a.compensateIssue(ctx, device, id, strayCredentialID(err)); cleanupErr != nil {
			return CredentialDelivery{}, text.Wrap(text.AppCredentialCleanupFailed, cleanupErr, err)
		}
		return CredentialDelivery{}, err
	}
	// 封装在落定之前做：封不出来就不下发。设备公钥转不成 X25519（记录坏了、低阶点）
	// 时把这张凭据撤掉并删掉意图行，下一轮心跳重新签——留一张签好却交不出去的
	// 凭据只会让设备停在「最新那张」上，等到过期都拿不到。
	sealed, err := sealToDevice(device.Pubkey, issued.secret)
	if err != nil {
		if cleanupErr := a.compensateIssue(ctx, device, id, ""); cleanupErr != nil {
			return CredentialDelivery{}, text.Wrap(text.AppCredentialCleanupFailed, cleanupErr, err)
		}
		return CredentialDelivery{}, err
	}
	if err := a.database.FinishCredential(id, issued.expiry); err != nil {
		// 意图行写不进去：私钥不能交出去。那张凭据在种子上还在，但本地有记录，
		// 删除设备时会按 id 撤掉。
		return CredentialDelivery{}, err
	}
	// 落库之后再记密文：库这一行写失败时那张凭据不该被重发，它连记录都没有。
	// 新的一张成为唯一可重发对象，上一张即使还没被确认也不再交付。
	previous := state.latest
	a.seals.remember(id, sealed, issued.expiry)
	if previous != nil {
		a.seals.forget(previous.CredentialID)
	}
	return CredentialDelivery{ID: id, Sealed: sealed, Expiry: issued.expiry}, nil
}

// compensateIssue 撤销一次失败签发可能建出的凭据：own 是这次请求先落下的意图行，
// stray 是种子在另一个 id 下多建的那张（本地没有记录）。只有种子确认撤销之后才删
// 记录并清掉密文。
//
// stray 的归属要先建立，因为一个 id 的归属推不出来：credential_id 全表唯一，把本
// 设备的一行插进去成功就说明没有别的记录声称过它，此后的撤销与删除都只落在这台设备
// 名下；插不进去说明那个 id 已经属于别的设备或另一条记录，不动它——撤掉别人的凭据
// 比留一张没人认领的凭据更糟。归属失败时只有错误留着，那个 id 不进补偿集合。
func (a *App) compensateIssue(ctx context.Context, device db.Device, own, stray string) error {
	ids := []string{own}
	var claimErr error
	if stray != "" {
		now := a.now()
		if err := a.database.BeginCredential(stray, device.PublicID, now.Unix(), now.Add(credentialIntentTTL).Unix()); err != nil {
			claimErr = fmt.Errorf("credential %s in the response does not belong to device %s: %w", stray, device.PublicID, err)
		} else {
			ids = append(ids, stray)
		}
	}
	_, revokeErr := a.revokeCredentials(ctx, device.PublicID, ids)
	return errors.Join(revokeErr, claimErr)
}

// RevokeCredential 撤销设备的全部凭据（含只记了意图的行），并清掉记录。设备
// 名下没有凭据时什么都不做；有记录却没有签发通道时明确失败，不能回答成功
// （记录留在库里，种子侧那张凭据仍然有效）。
func (a *App) RevokeCredential(ctx context.Context, publicID string) error {
	unlock, err := a.locks.lock(ctx, publicID)
	if err != nil {
		return err
	}
	defer unlock()
	return a.revokeDeviceLocked(ctx, publicID)
}

// revokeDeviceLocked 撤销一台设备名下的全部记录，调用方必须持有设备锁。
func (a *App) revokeDeviceLocked(ctx context.Context, publicID string) error {
	creds, err := a.database.ListCredentials(publicID)
	if err != nil {
		return err
	}
	if len(creds) == 0 {
		return nil
	}
	if a.credential == nil {
		return ErrCredentialChannelUnconfigured
	}
	ids := make([]string, 0, len(creds))
	for _, row := range creds {
		ids = append(ids, row.CredentialID)
	}
	_, err = a.revokeCredentials(ctx, publicID, ids)
	return err
}

// revokeCredentials 是唯一执行撤销的机制，调用方必须持有设备锁：先把每个 id 落成
// 待撤销，再让种子撤销，确认之后删记录并释放密文，返回真正删掉的 id 集合与第一个
// 错误。整批共用一个总时限；一张失败不放弃其余——撤销是幂等的，能撤掉的多撤一张。
//
// 先落库再动外部系统：意图写不下去就不撤销（否则种子那边已经没了，本地还留着一条
// 看起来有效的记录）；种子确认之后删除失败，记录停待撤销状态，不会再把它们当成
// 有效凭据，只等下一次重试删除。
func (a *App) revokeCredentials(ctx context.Context, devicePublicID string, ids []string) (credentialIDs, error) {
	var firstErr error
	marked := make([]string, 0, len(ids))
	for _, id := range ids {
		if err := a.database.MarkCredentialRevoking(devicePublicID, id); err != nil {
			if firstErr == nil {
				firstErr = err
			}
			continue
		}
		marked = append(marked, id)
	}
	if len(marked) == 0 {
		return nil, firstErr
	}
	ctx, cancel := context.WithTimeout(ctx, credentialRevokeTimeout)
	defer cancel()
	done := make(credentialIDs, len(marked))
	for _, id := range marked {
		if err := a.credential.revoke(ctx, id); err != nil {
			if firstErr == nil {
				firstErr = err
			}
			continue
		}
		a.seals.forget(id)
		if err := a.database.DeleteCredential(devicePublicID, id); err != nil {
			if firstErr == nil {
				firstErr = err
			}
			continue
		}
		done[id] = struct{}{}
	}
	return done, firstErr
}

// credentialStepLocked 是心跳对一台设备凭据做的全部决定与动作：确认切换、重发、
// 按需签发。调用方必须持有该设备的锁，device 就是锁内读到的当前行——绑定已在
// 入口处复核，这里不再重复判断身份。
//
// 锁内一次读出完整快照，形成「最新已签发记录 / 上报的 id 是否还在 / 可重发密文」
// 几个已知值，再按上报的 credentialId 分档：
//
//   - 与最新签发的一致：确认切换，丢掉它的密文并撤销其余记录；只有进入续期窗口
//     才续签。
//   - 报着库里还有的旧 id：core 还没重启完，或者管理端刚签发了一张而设备还不知道。
//     有密文就先重发，否则冷却外补签一张。
//   - 报着库里已经没有的 id（含已经落成待撤销的）：那张已经作废，设备拿着一份
//     种子不认的凭据重连，永远等不到「切过去」那一刻。立即补签，不适用冷却。
//   - none：客户端声明本地没有凭据，有密文就重发，否则冷却外签一张。
//   - 空串：正式节点不使用凭据（客户端还没起 core 时也报空串），既不确认也不签发。
//
// 冷却复用 CredentialNoneCooldown：报 none 与报旧 id 都可能每轮心跳都命中，
// 没有它就会一直签。报着一张已删除的 id 同样每轮都命中，但客户端把新凭据落盘
// 之后就改报新的那张（core 还没起来时报空串），不需要冷却覆盖；冷却反而会把
// 「凭据被删掉」拖成五分钟的掉线。代价是客户端一直写不进 credential.json 时
// 每轮都会签一张，与报 none 的情形相同，只是不受冷却限制。
func (a *App) credentialStepLocked(ctx context.Context, device db.Device, reportedID string) (*CredentialDelivery, error) {
	if a.credential == nil || reportedID == "" {
		return nil, nil
	}
	now := a.now().Unix()
	state, err := a.loadCredentialState(device.PublicID)
	if err != nil {
		return nil, err
	}
	state.reportedExists = reportedID != CredentialNone && state.contains(reportedID)
	// 报上的 id 就是「设备手上是哪一张」的证据：none 也一样——它声明手上没有凭据。
	use := credentialUse{known: true}
	if state.reportedExists {
		use.keep = reportedID
	}
	// 设备已经用上最新那张：确认切换，丢掉它的密文并撤销其余记录；随后只按
	// 续期窗口决定要不要签下一张。
	if state.latest != nil && reportedID == state.latest.CredentialID {
		if err := a.confirmLocked(ctx, device, &state, reportedID); err != nil {
			return nil, err
		}
		if state.latest.ExpiresAt-now >= int64(CredentialRenewBefore/time.Second) {
			return nil, nil
		}
		delivery, err := a.issueLocked(ctx, device, &state, use)
		if err != nil {
			return nil, err
		}
		return &delivery, nil
	}
	// 最新那张签好了却没送到设备手上：设备报 none、或报一张仍在库里的旧 id 时
	// 原样重发，不再向种子要一张。报一张已不在库里的 id 不在其中——那张已经作废，
	// 设备要的是新凭据，重发旧的那张只会让它退回一个可能失效的身份。
	if state.latest != nil && (reportedID == CredentialNone || state.reportedExists) {
		if sealed, ok := a.seals.take(state.latest.CredentialID, now); ok {
			return &CredentialDelivery{ID: state.latest.CredentialID, Sealed: sealed, Expiry: state.latest.ExpiresAt}, nil
		}
	}
	// 签发条件：没有记录、或上报的 id 已不在库里时立即签；报 none 与报一张仍在
	// 库里的旧 id 都要先过冷却。
	if state.latest != nil && (reportedID == CredentialNone || state.reportedExists) {
		if now-state.latest.CreatedAt < int64(CredentialNoneCooldown/time.Second) {
			return nil, nil
		}
	}
	delivery, err := a.issueLocked(ctx, device, &state, use)
	if err != nil {
		return nil, err
	}
	return &delivery, nil
}

// confirmLocked 处理设备已用上最新那张：丢掉它的密文，撤销并删除其余全部记录。
// 调用方必须持有设备锁；确认之后最新那张仍是原来那一条。
func (a *App) confirmLocked(ctx context.Context, device db.Device, state *credentialState, latestID string) error {
	a.seals.forget(latestID)
	others := make([]string, 0, len(state.rows))
	for _, row := range state.rows {
		if row.CredentialID != latestID {
			others = append(others, row.CredentialID)
		}
	}
	done, err := a.revokeCredentials(ctx, device.PublicID, others)
	state.remove(done)
	return err
}

// LatestCredential 返回设备最新签发的那张凭据。
func (a *App) LatestCredential(publicID string) (db.Credential, error) {
	return a.database.LatestCredential(publicID)
}
