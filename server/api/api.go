// Package api is the HTTP interface described by contract/.
package api

import (
	"errors"
	"io/fs"
	"log/slog"
	"net/http"
	"net/netip"
	"time"

	"mesh-server/app"
	"mesh-server/core"
	"mesh-server/httpx"
	"mesh-server/logbuf"
	"mesh-server/text"
)

// sessionTTL is how long one issued credential lives.
const sessionTTL = 30 * 24 * time.Hour

// Options wires a Server to the application and to its deployment settings.
type Options struct {
	App *app.App
	// Static is the embedded frontend build (frontend/dist).
	Static fs.FS
	// Logger defaults to slog.Default().
	Logger *slog.Logger
	// ReadyzToken protects /readyz when it is not empty.
	ReadyzToken string
	// TokenHash verifies the AUTH_TOKEN a client presents to /api/auth.
	TokenHash *core.TokenHash
	// SessionKey signs the issued credentials. An empty key is replaced by a
	// random one, which just means every restart invalidates old credentials.
	SessionKey []byte
	// TrustedProxies are the peers whose forwarding headers are believed. An
	// empty list trusts nobody, which is the default.
	TrustedProxies []netip.Prefix
	// Logs is the in-memory tail of this process's log. Nil means the log
	// endpoint answers with an empty list.
	Logs *logbuf.Buffer
	// Concurrency gates; zero means the documented default. The admin surface
	// and the device surface each get their own APIConcurrency-sized gate, so a
	// flood of device requests cannot starve the console. Heartbeats get a third,
	// much wider gate of their own: registration is unauthenticated and can hold
	// its slot for the whole body-read timeout, while every configured device
	// needs a heartbeat every 30 seconds.
	MaxAuthConcurrency      int
	MaxAPIConcurrency       int
	MaxHeartbeatConcurrency int
	MaxStaticConcurrency    int
	// Sleep is how a login waits out the minimum round trip; tests replace it
	// to keep the test suite fast. Nil sleeps for real.
	Sleep func(time.Duration)
}

// Server holds the HTTP state: the token hash, the signing key and the nonce
// replay cache.
type Server struct {
	app           *app.App
	logger        *slog.Logger
	logs          *logbuf.Buffer
	static        fs.FS
	index         []byte
	readyzToken   string
	proxies       []netip.Prefix
	authGate      *httpx.Gate
	apiGate       *httpx.Gate
	heartbeatGate *httpx.Gate
	staticGate    *httpx.Gate
	readyzGate    *httpx.Gate
	tokenHash     *core.TokenHash
	sessionKey    []byte
	nonces        *core.NonceCache
	sleep         func(time.Duration)
}

// New returns a Server with fresh session and nonce state.
func New(opts Options) *Server {
	logger := opts.Logger
	if logger == nil {
		logger = slog.Default()
	}
	apiSlots := orDefault(opts.MaxAPIConcurrency, 128)
	s := &Server{
		app:           opts.App,
		logger:        logger,
		logs:          opts.Logs,
		static:        opts.Static,
		readyzToken:   opts.ReadyzToken,
		proxies:       opts.TrustedProxies,
		authGate:      httpx.NewGate(orDefault(opts.MaxAuthConcurrency, 32)),
		apiGate:       httpx.NewGate(apiSlots),
		heartbeatGate: httpx.NewGate(orDefault(opts.MaxHeartbeatConcurrency, 255)),
		staticGate:    httpx.NewGate(orDefault(opts.MaxStaticConcurrency, 64)),
		readyzGate:    httpx.NewGate(4),
		tokenHash:     opts.TokenHash,
		sessionKey:    opts.SessionKey,
		nonces:        core.NewNonceCache(core.ClockSkew),
		sleep:         opts.Sleep,
	}
	if s.sleep == nil {
		s.sleep = time.Sleep
	}
	if len(s.sessionKey) == 0 {
		key, err := core.RandomBytes(core.SessionKeyBytes)
		if err != nil {
			// Without a signing key no credential can be trusted, so refuse to
			// build a server that would accept none of them silently.
			panic("api: generate session key: " + err.Error())
		}
		s.sessionKey = key
	}
	if s.static != nil {
		if raw, err := fs.ReadFile(s.static, "index.html"); err == nil {
			s.index = raw
		} else {
			logger.Warn("frontend build has no index.html", "error", err)
		}
	}
	return s
}

func orDefault(value, fallback int) int {
	if value <= 0 {
		return fallback
	}
	return value
}

// DeviceHandler returns the public device API. Only this surface's routes are
// registered: the admin API and the console do not exist on this listener, so
// their paths answer 404 rather than being hidden behind an authorization check.
func (s *Server) DeviceHandler() http.Handler {
	return s.surface(func(_ *http.ServeMux, register routeRegistrar) {
		// Probes belong to the device surface: kubelet reaches them from the host.
		register("GET", "/livez", s.handleLivez)
		register("GET", "/readyz", s.withGate(s.readyzGate, s.handleReadyz))
		// 设备面只有心跳一道闸：每台设备每 30 秒发一次，闸门限住的是同时在处理的
		// 请求体读取与验签。
		register("POST", "/api/v1/heartbeat", s.withGate(s.heartbeatGate, s.handleHeartbeat))
	})
}

// AdminHandler returns the console, its assets and the admin API. It shares the
// Server with DeviceHandler — the session key and the device nonce cache are the
// same instance — but registers none of the device routes.
func (s *Server) AdminHandler() http.Handler {
	return s.surface(func(mux *http.ServeMux, register routeRegistrar) {
		// Console entry. It is a 302 to /admin, not a page of its own.
		mux.HandleFunc("GET /{$}", func(w http.ResponseWriter, r *http.Request) {
			http.Redirect(w, r, "/admin", http.StatusFound)
		})
		// 登录是唯一不带前缀的管理入口：它自己就是凭据的来源，放进 /api/admin 没有意义。
		register("POST", "/api/auth", s.withGate(s.authGate, s.handleAuth))
		// Everything under /api/admin is bearer-guarded. The endpoints are declared
		// in managementRoutes: registration and the auth regression test walk the
		// same list, so a new endpoint cannot be added without being covered.
		for _, route := range managementRoutes {
			register(route.method, route.path, s.admin(func(w http.ResponseWriter, r *http.Request) {
				route.handle(s, w, r)
			}))
		}
		// Console pages and their assets.
		register("GET", "/admin", s.withGate(s.staticGate, s.handleIndex))
		register("GET", "/admin/{path...}", s.withGate(s.staticGate, s.handleAsset))
	})
}

// AdminRoute is one management endpoint: an HTTP method and a path pattern.
type AdminRoute struct {
	Method string
	Path   string
}

// adminRoute is one row of the management route table: the handler as a method
// expression so the table does not need a closure per endpoint.
type adminRoute struct {
	method string
	path   string
	handle func(*Server, http.ResponseWriter, *http.Request)
}

// managementRoutes is the only declaration of the /api/admin surface. Every
// entry is registered through s.admin, and AdminRoutes exposes the same list to
// the auth regression test.
var managementRoutes = []adminRoute{
	{"GET", "/api/admin/template", (*Server).handleTemplate},
	{"PUT", "/api/admin/template", (*Server).handleSaveTemplate},
	{"GET", "/api/admin/services", (*Server).handleServices},
	{"PUT", "/api/admin/services", (*Server).handleSaveServices},
	{"GET", "/api/admin/devices", (*Server).handleListDevices},
	{"POST", "/api/admin/devices", (*Server).handleCreateDevice},
	{"GET", "/api/admin/devices/{id}", (*Server).handleGetDevice},
	{"PUT", "/api/admin/devices/{id}", (*Server).handleUpdateDevice},
	{"DELETE", "/api/admin/devices/{id}", (*Server).handleDeleteDevice},
	{"POST", "/api/admin/devices/{id}/pubkey", (*Server).handleRebindKey},
	{"POST", "/api/admin/devices/{id}/credential", (*Server).handleIssueCredential},
	{"DELETE", "/api/admin/devices/{id}/credential", (*Server).handleRevokeCredential},
	{"PUT", "/api/admin/devices/{id}/group", (*Server).handleSetDeviceGroup},
	{"PUT", "/api/admin/layout", (*Server).handleDeviceLayout},
	// Device groups and the layout the console saves after a drag.
	{"GET", "/api/admin/groups", (*Server).handleListGroups},
	{"POST", "/api/admin/groups", (*Server).handleCreateGroup},
	{"PUT", "/api/admin/groups/{id}", (*Server).handleUpdateGroup},
	{"DELETE", "/api/admin/groups/{id}", (*Server).handleDeleteGroup},
	{"GET", "/api/admin/releases", (*Server).handleListReleases},
	{"PUT", "/api/admin/releases", (*Server).handlePublishRelease},
	{"DELETE", "/api/admin/releases/{platform...}", (*Server).handleDeleteRelease},
	// 日志页读进程内最近的一段日志。
	{"GET", "/api/admin/logs", (*Server).handleListLogs},
}

// AdminRoutes returns the management route table as method/path pairs. The auth
// regression test enumerates it so a new endpoint cannot be added to the table
// without also being checked for the bearer guard.
func AdminRoutes() []AdminRoute {
	routes := make([]AdminRoute, len(managementRoutes))
	for i, route := range managementRoutes {
		routes[i] = AdminRoute{Method: route.method, Path: route.path}
	}
	return routes
}

// routeRegistrar registers one method on one path and records the method so a
// 405 can answer with an Allow header.
type routeRegistrar func(method, path string, h http.HandlerFunc)

// surface builds one listener around its own route set. The two constructors
// share this: the method fallback, the site-wide 404 and the middleware are the
// same on both sides, while the routes are not.
func (s *Server) surface(routes func(mux *http.ServeMux, register routeRegistrar)) http.Handler {
	mux := http.NewServeMux()
	methods := make(map[string][]string)
	fallbacks := make(map[string]struct{})

	// register answers 405 on a known path instead of letting the site-wide 404
	// shadow it, and records the methods so Allow can name them.
	register := func(method, path string, h http.HandlerFunc) {
		mux.HandleFunc(method+" "+path, h)
		methods[path] = append(methods[path], method)
		if _, done := fallbacks[path]; done {
			return
		}
		fallbacks[path] = struct{}{}
		mux.HandleFunc(path, func(w http.ResponseWriter, r *http.Request) {
			s.methodNotAllowed(w, methods[path])
		})
	}

	routes(mux, register)
	// Anything else, with or without a method, is a miss.
	mux.HandleFunc("/", handleNotFound)
	// 语言协商在所有路由外面：每个响应都带 Content-Language 与 Vary。
	return s.withObservability(withLanguage(mux))
}

// admin guards an endpoint with the bearer credential.
func (s *Server) admin(h http.HandlerFunc) http.HandlerFunc {
	return s.withGate(s.apiGate, s.withBearer(h))
}

// withGate answers 503 right away when the route is already at its capacity.
func (s *Server) withGate(gate *httpx.Gate, next http.HandlerFunc) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		if !gate.Acquire() {
			writeBusy(w)
			return
		}
		defer gate.Release()
		next(w, r)
	}
}

// codeBusy is the body of every 503: the request was not processed and may be
// retried unchanged. 认证失败有自己的 401，两者不能混：设备把 401 当成身份失效，
// 把服务端容量不足当成身份失效就会清掉一个还有效的身份。
const codeBusy = "busy"

// writeBusy answers a request the server cannot process right now: a gate at its
// concurrency limit, or a replay cache that is full.
func writeBusy(w http.ResponseWriter) {
	w.Header().Set("Retry-After", "1")
	httpx.WriteError(w, http.StatusServiceUnavailable, codeBusy)
}

// writeValidationError answers a rejected admin input: the business layer returns
// an error carrying an id and its arguments, and this is the only place that
// renders it into a detail, in the request's language. Any other error is a
// server failure and is logged instead of becoming a 400.
func (s *Server) writeValidationError(w http.ResponseWriter, r *http.Request, code, operation string, err error) {
	message, ok := errors.AsType[*text.Error](err)
	if !ok {
		s.logger.Error(operation, slog.Any("error", err))
		httpx.WriteError(w, http.StatusInternalServerError, "internal")
		return
	}
	httpx.WriteErrorDetail(w, http.StatusBadRequest, code, message.ErrorIn(requestLanguage(r)))
}

func (s *Server) clientIP(r *http.Request) string {
	return httpx.ClientIP(r, s.proxies)
}
