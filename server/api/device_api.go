package api

import (
	"encoding/base64"
	"encoding/json"
	"errors"
	"net/http"

	"mesh-server/app"
	"mesh-server/core"
	"mesh-server/httpx"
)

const codeUnauthorized = "unauthorized"

// heartbeatRequest 是心跳请求体：认证字段与业务字段放在同一个 JSON 里，
// 请求头不承担认证。公钥是唯一的句柄：服务端按它找到槽位，签名证明调用方确实
// 持着对应的私钥。
type heartbeatRequest struct {
	Pubkey     string `json:"pubkey"`
	Hostname   string `json:"hostname"`
	Timestamp  string `json:"timestamp"`
	Nonce      string `json:"nonce"`
	Signature  string `json:"signature"`
	Platform   string `json:"platform"`
	ConfigHash string `json:"configHash"`
	AppVersion string `json:"appVersion"`
	// CredentialID 是客户端正在用的凭据。它参与签名：报上最新那张会让控制面撤销
	// 其余凭据，所以它是状态转换的输入，不是可以随手改的观测值。正式节点用空串。
	CredentialID string `json:"credentialId"`
	// Runtime 是这台机器此刻的样子（core 在不在跑、连不连得上探测点）。它不进
	// 签名，服务端只原样存：它描述客户端看到的事实，不改变任何授权决定。缺省表示
	// 这次没报，保留上一次的值。
	Runtime json.RawMessage `json:"runtime"`

	// ServicesHash 是设备手上那份服务清单的 hash（不进签名）。它只决定这一轮
	// 要不要重发清单，不改变任何状态；空串表示客户端手里没有清单。
	ServicesHash string `json:"servicesHash"`
}

// deviceAuth verifies a signed request and returns the identity it proved. On
// failure it has already written a 401 response and never reveals which check
// failed. It reads the device, never writes it: the observation belongs to the
// business entry, which records it once under the device lock.
func (s *Server) deviceAuth(w http.ResponseWriter, r *http.Request, creds heartbeatRequest) (app.DeviceAuth, bool) {
	// 值域先于一切：签名原文按 \n 拼接，一个带换行的字段就能把同一段文本拆成
	// 另一组字段。形状不对与签名错误走同一条 401，响应不说明是哪一步失败的。
	fields := core.DeviceRequestFields{
		Pubkey:       creds.Pubkey,
		Timestamp:    creds.Timestamp,
		Nonce:        creds.Nonce,
		Platform:     creds.Platform,
		ConfigHash:   creds.ConfigHash,
		AppVersion:   creds.AppVersion,
		Signature:    creds.Signature,
		CredentialID: creds.CredentialID,
	}
	if err := fields.Validate(); err != nil {
		httpx.WriteError(w, http.StatusUnauthorized, codeUnauthorized)
		return app.DeviceAuth{}, false
	}
	pubkey := creds.Pubkey
	timestamp := creds.Timestamp
	nonce := creds.Nonce
	signature := creds.Signature
	device, found, err := s.app.DeviceByPubkey(pubkey)
	if err != nil {
		s.logger.Error("load device", "pubkey", pubkey, "error", err)
		httpx.WriteError(w, http.StatusInternalServerError, "internal")
		return app.DeviceAuth{}, false
	}
	if !found {
		httpx.WriteError(w, http.StatusUnauthorized, codeUnauthorized)
		return app.DeviceAuth{}, false
	}
	now := s.app.Now()
	signedAt, err := core.CheckTimestamp(timestamp, now)
	if err != nil {
		httpx.WriteError(w, http.StatusUnauthorized, codeUnauthorized)
		return app.DeviceAuth{}, false
	}
	signing := core.SigningString(r.Method, r.URL.Path, pubkey, timestamp, nonce, creds.Platform, creds.ConfigHash, creds.AppVersion, creds.CredentialID)
	if err := core.VerifySignature(device.Pubkey, signature, []byte(signing)); err != nil {
		httpx.WriteError(w, http.StatusUnauthorized, codeUnauthorized)
		return app.DeviceAuth{}, false
	}
	switch s.nonces.Claim(nonce, now, signedAt) {
	case core.NonceReplay:
		httpx.WriteError(w, http.StatusUnauthorized, codeUnauthorized)
		return app.DeviceAuth{}, false
	case core.NonceExhausted:
		// 缓存饱和是服务端容量：这次请求没有被处理，设备身份也没有被否定。
		writeBusy(w)
		return app.DeviceAuth{}, false
	}
	// 认证主体带上验签用的那把公钥：槽位在认证与业务写入之间换了钥匙时，条件写入
	// 匹配不上，这次请求什么都不写。
	return app.DeviceAuth{PublicID: device.PublicID, Pubkey: device.Pubkey}, true
}

// maxRuntimeBytes 限制运行时观测：它是几个布尔字段加一句失败原因，1 KiB 足够。
// 不设上限时任何设备都能把任意长的文本写进每一条设备记录。
const maxRuntimeBytes = 1 << 10

// maxServicesHashBytes 限制上报的清单 hash。它不进签名，但仍是请求体的一部分：
// 形状不对按 400 拒绝，免得上限外的文本进日志。
const maxServicesHashBytes = 64

// validServicesHash 检查上报的清单 hash：可打印 ASCII，不超过上限。空串合法，
// 表示客户端手里没有清单。
func validServicesHash(hash string) bool {
	if len(hash) > maxServicesHashBytes {
		return false
	}
	for i := 0; i < len(hash); i++ {
		if hash[i] < 0x20 || hash[i] > 0x7e {
			return false
		}
	}
	return true
}

// decodeRuntime 把上报的观测规范成要落库的原文。缺省返回空串（保留上一次的值）；
// 形状不是 JSON 对象、或超出上限，返回 false 由调用方按 400 拒绝。
func decodeRuntime(raw json.RawMessage) (string, bool) {
	if len(raw) == 0 {
		return "", true
	}
	if len(raw) > maxRuntimeBytes {
		return "", false
	}
	var object map[string]json.RawMessage
	if err := json.Unmarshal(raw, &object); err != nil {
		return "", false
	}
	// 显式 null 解成 nil map 且不报错，而它不符合「runtime 是对象」的契约：
	// 存下去会让下一次观测继承一个解不开的值。
	if object == nil {
		return "", false
	}
	return string(raw), true
}

// updateInfo points a client at the published build. Version is only sent to a
// device reporting an older one (app.NeedsUpdate); sha256 lets the client verify
// the download after the fact. AutoUpdate 是这个包自己带的选择——发布方决定它
// 能不能自己装，设备是不是无人值守不参与判断，所以它跟着 appUpdate 走，永远有值。
//
// 字段集合固定：只要这个 offer 出现，url、sha256、signature 就一定在里面（发布
// 要求 appUrl 非空，摘要与签名在发布时算出）。notes 是固定字段，可以是空串。
// 「这份我手上已经有」由客户端按版本与摘要自己判，服务端不回第二种形状。
type updateInfo struct {
	Version string `json:"version"`
	URL     string `json:"url"`
	Notes   string `json:"notes"`
	SHA256  string `json:"sha256"`
	// Signature 覆盖 {client, platform, version, sha256}（MESH3 行串）。客户端
	// 验不过就拒装——摘要来自控制面、内容来自任意地址，签名把这一对绑在一起。
	Signature string `json:"signature"`
	// AutoUpdate 是设备级覆盖后的结果，每轮心跳取当前值：管理员可能刚改过。
	AutoUpdate bool `json:"autoUpdate"`
}

// launcherInfo points a client at the launcher published for its platform. It
// rides along with every heartbeat that has a body, not only when it changed:
// the client hashes the launcher it already has itself, so the server has
// nothing to compare and cannot tell whether the local copy is current.
type launcherInfo struct {
	Version   string `json:"version"`
	URL       string `json:"url"`
	SHA256    string `json:"sha256"`
	Signature string `json:"signature"`
	// AutoUpdate 是设备级覆盖后的结果：手动时客户端只记下这一份，不自动替换。
	AutoUpdate bool `json:"autoUpdate"`
}

// servicesDelivery 是整份服务清单与它的 hash。hash 由控制面算，客户端只比较、
// 不重算：它唯一的用途是判断这份与手上那份是否相同（contract/device-api.md
// 「服务清单」）。
type servicesDelivery struct {
	Hash   string             `json:"hash"`
	Groups []app.ServiceGroup `json:"groups"`
}

// heartbeatResponse 按内容性质分两组：`Update` 是设备该收敛到的东西，`Credential`
// 是身份材料。组内子项各自独立，没有就不出现；两组都没有时正文是空对象。
type heartbeatResponse struct {
	Update     *updateGroup    `json:"update,omitempty"`
	Credential *credentialInfo `json:"credential,omitempty"`
}

// updateGroup 是设备该收敛到的三样东西：配置、客户端包、启动器。
type updateGroup struct {
	// Config 只在设备上报的摘要与记录不一致时出现；出现就是整份正文。
	Config *configDelivery `json:"config,omitempty"`
	// App 只在设备版本更旧时出现。
	App *updateInfo `json:"app,omitempty"`
	// Launcher 该平台配了就每轮都带：服务端不持有客户端手里那份，比不了。
	Launcher *launcherInfo `json:"launcher,omitempty"`
	// Services 只在设备上报的 hash 与当前清单不同时出现。
	Services *servicesDelivery `json:"services,omitempty"`
}

// configDelivery 是整份 config.toml 的正文与它的摘要。
type configDelivery struct {
	Hash string `json:"hash"`
	// Base64 是整份 config.toml 的 UTF-8 字节做标准 base64：配置只有几 KB，随心跳
	// 一起回去就不必让客户端再发一次请求。
	Base64 string `json:"base64"`
}

// credentialInfo 是新签发的一张凭据：三字段同进同出，不下发时整个对象不出现。
type credentialInfo struct {
	ID string `json:"id"`
	// Sealed 是封给设备公钥的那条私钥。明文的那一份没有任何完整性保护，而心跳可能
	// 走明文 HTTP，所以它只以信封的形式过网。
	Sealed string `json:"sealed"`
	Expiry int64  `json:"expiry"`
}

func (s *Server) handleHeartbeat(w http.ResponseWriter, r *http.Request) {
	body, err := httpx.ReadBodyLimit(w, r, httpx.HeartbeatBodyBytes)
	if err != nil {
		httpx.WriteError(w, http.StatusBadRequest, "bad_request")
		return
	}
	var req heartbeatRequest
	if err := json.Unmarshal(body, &req); err != nil {
		httpx.WriteError(w, http.StatusBadRequest, "bad_request")
		return
	}
	// hostname 不参与签名，但会落库并在控制台显示：长度同样要有上限。
	if len(req.Hostname) > core.MaxHostnameBytes {
		httpx.WriteError(w, http.StatusBadRequest, "invalid_request")
		return
	}
	if !validServicesHash(req.ServicesHash) {
		httpx.WriteError(w, http.StatusBadRequest, "invalid_request")
		return
	}
	// runtime 也不参与签名，同样会落库并在控制台显示。它必须是对象：数组、字符串
	// 之类形状不对的观测没有意义，存下去只会让面板显示一个解不开的东西。
	runtimeJSON, ok := decodeRuntime(req.Runtime)
	if !ok {
		httpx.WriteError(w, http.StatusBadRequest, "invalid_request")
		return
	}
	auth, ok := s.deviceAuth(w, r, req)
	if !ok {
		return
	}
	// 整个业务动作在 app 里一次完成：锁内复核绑定、一次条件写入、再按写出来的
	// 那一行规划响应与凭据步骤。api 不写设备，也不切换快照。
	result, err := s.app.Heartbeat(r.Context(), auth, app.HeartbeatObservation{
		Hostname:     req.Hostname,
		ConfigHash:   req.ConfigHash,
		AppVersion:   req.AppVersion,
		Platform:     req.Platform,
		CredentialID: req.CredentialID,
		Runtime:      runtimeJSON,
		IP:           s.clientIP(r),
		ServicesHash: req.ServicesHash,
	})
	if err != nil {
		// 认证之后换绑或删除插进来：这次请求的身份已经不持有槽位，什么都不回。
		if errors.Is(err, app.ErrIdentityChanged) || errors.Is(err, app.ErrNotFound) {
			httpx.WriteError(w, http.StatusUnauthorized, codeUnauthorized)
			return
		}
		s.logger.Error("heartbeat", "id", auth.PublicID, "error", err)
		httpx.WriteError(w, http.StatusInternalServerError, "internal")
		return
	}
	// 没有变化时正文是空对象：响应仍是 200 而非 204，客户端按同一段代码解析。
	resp := heartbeatResponse{}
	var update updateGroup
	if result.Config != nil {
		update.Config = &configDelivery{
			Hash:   result.Config.Hash,
			Base64: base64.StdEncoding.EncodeToString([]byte(result.Config.TOML)),
		}
	}
	if result.Update != nil {
		update.App = &updateInfo{
			Version:    result.Update.Version,
			URL:        result.Update.URL,
			Notes:      result.Update.Notes,
			SHA256:     result.Update.SHA256,
			Signature:  result.Update.Signature,
			AutoUpdate: result.Update.AutoUpdate,
		}
	}
	if result.Launcher != nil {
		update.Launcher = &launcherInfo{
			Version:    result.Launcher.Version,
			URL:        result.Launcher.URL,
			SHA256:     result.Launcher.SHA256,
			Signature:  result.Launcher.Signature,
			AutoUpdate: result.Launcher.AutoUpdate,
		}
	}
	if result.Services != nil {
		update.Services = &servicesDelivery{Hash: result.Services.Hash, Groups: result.Services.Groups}
	}
	if update.Config != nil || update.App != nil || update.Launcher != nil || update.Services != nil {
		resp.Update = &update
	}
	if result.Credential != nil {
		resp.Credential = &credentialInfo{
			ID:     result.Credential.ID,
			Sealed: result.Credential.Sealed,
			Expiry: result.Credential.Expiry,
		}
	}
	httpx.WriteJSON(w, http.StatusOK, resp)
}
