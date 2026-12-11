// Package app holds the control plane's use cases: the startup work, the device
// lifecycle and the client release devices compare themselves against.
package app

import (
	"context"
	"crypto/ed25519"
	"fmt"
	"net/http"
	"net/netip"
	"os"
	"path/filepath"
	"runtime"
	"strings"
	"sync"
	"time"

	"mesh-server/app/publish"
	"mesh-server/db"
	"mesh-server/signing"
)

const (
	databaseName = "mesh.db"
	templateName = "peer.default.toml"
)

// databaseFiles are DATA_DIR's database and the sidecars SQLite opens beside it
// in WAL mode. The sidecars may not exist yet and are therefore best-effort.
var databaseFiles = []string{databaseName, databaseName + "-wal", databaseName + "-shm"}

// Options carries the injectable parts of the environment.
type Options struct {
	// Now is the clock used for tokens, timestamps and status; tests replace it.
	Now func() time.Time
	// FetchClient downloads a published package so its digests can be computed.
	// Nil selects the hardened client, which refuses loopback and private
	// addresses; tests that publish from a local server pass their own.
	FetchClient *http.Client
	// FetchAllow lists the prefixes the hardened client may reach even though
	// they are not public, such as an operator-owned file server on the mesh.
	FetchAllow []netip.Prefix
	// CredentialCLI 是 easytier-cli 的路径，CredentialRPC 是种子 management RPC
	// 的地址（经宿主的转发服务）。CLI 为空时不提供签发能力。
	CredentialCLI string
	CredentialRPC string
	// ReleasePublicKey 是校验发布签名用的公钥。nil 表示用编进二进制的这把
	// （signing.DefaultPublicKey）；测试在这里放自己的密钥对，这样才能构造出
	// 一个真正有效的签名。它不改变信任锚：客户端用的是它自己那份常量。
	ReleasePublicKey ed25519.PublicKey
}

// App owns DATA_DIR: the SQLite database, peer.default.toml and services.json.
// Nothing outside DATA_DIR is state, and DATA_DIR holds no configuration.
type App struct {
	dataDir  string
	database *db.DB
	now      func() time.Time
	// locks 按设备串行化凭据生命周期：删除、换绑、确认、签发对同一台设备排队。
	locks *keyedLock
	// pubkeyOwnership 串行化公钥归属变更：创建槽位与换钥匙都在它之内确认目标
	// 钥匙空闲，并在提交前保持这个判断。按设备锁只管同一台设备内部的身份与
	// 凭据时序，管不到另一台设备同时抢同一把钥匙。等待跟着请求结束，与设备锁
	// 一致：排队中的管理请求被取消后不该继续占着处理额度。
	pubkeyOwnership *pubkeyOwnership
	// credential 为空表示这台控制面没有配置签发通道。
	credential *credentialIssuer
	// seals 保存签好了但还没被设备确认的凭据密文，供原样重发一次；只在内存里，
	// 进程退出即丢失。
	seals sealCache
	// publisher 下载并校验发布工件：入参是地址与签名，出参是版本与摘要。
	// 它持有下载客户端与发布公钥，App 不个别保存这两样。
	publisher *publish.Verifier
	// services 是下发的服务清单。servicesMu 让管理面的整体替换与心跳读取互斥；
	// 清单只在启动时读文件，之后由 SetServices 维护。
	servicesMu sync.RWMutex
	services   ServicesSnapshot
}

// Open prepares DATA_DIR and returns the ready application.
func Open(dataDir string, opts Options) (*App, error) {
	if strings.TrimSpace(dataDir) == "" {
		return nil, fmt.Errorf("data directory is empty")
	}
	if err := os.MkdirAll(dataDir, 0o700); err != nil {
		return nil, fmt.Errorf("create data directory: %w", err)
	}
	if err := os.Chmod(dataDir, 0o700); err != nil {
		return nil, fmt.Errorf("tighten data directory: %w", err)
	}
	services, err := loadServices(dataDir)
	if err != nil {
		return nil, err
	}
	database, err := db.Open(filepath.Join(dataDir, databaseName))
	if err != nil {
		return nil, err
	}
	if err := tightenDatabasePermissions(dataDir); err != nil {
		_ = database.Close()
		return nil, err
	}
	releaseKey := opts.ReleasePublicKey
	if releaseKey == nil {
		releaseKey = signing.DefaultPublicKey()
	}
	fetch := opts.FetchClient
	if fetch == nil {
		fetch = publish.NewFetchClient(opts.FetchAllow)
	}
	a := &App{
		dataDir:         dataDir,
		database:        database,
		now:             opts.Now,
		publisher:       publish.New(fetch, releaseKey),
		locks:           newKeyedLock(),
		pubkeyOwnership: newPubkeyOwnership(),
		services:        services,
	}
	if strings.TrimSpace(opts.CredentialCLI) != "" {
		a.credential = &credentialIssuer{
			cliPath: strings.TrimSpace(opts.CredentialCLI),
			rpcAddr: strings.TrimSpace(opts.CredentialRPC),
		}
	}
	if a.now == nil {
		a.now = time.Now
	}
	return a, nil
}

// Close releases the database.
func (a *App) Close() error {
	return a.database.Close()
}

// Now is the application clock.
func (a *App) Now() time.Time { return a.now() }

// Probe verifies that DATA_DIR has the expected permissions and that the
// database can be written to and cleaned up again.
func (a *App) Probe(ctx context.Context) error {
	info, err := os.Stat(a.dataDir)
	if err != nil {
		return fmt.Errorf("stat data directory: %w", err)
	}
	if !info.IsDir() {
		return fmt.Errorf("data directory %s is not a directory", a.dataDir)
	}
	if runtime.GOOS != "windows" {
		if info.Mode().Perm() != 0o700 {
			return fmt.Errorf("data directory permissions are %04o, want 0700", info.Mode().Perm())
		}
		databaseInfo, err := os.Stat(filepath.Join(a.dataDir, databaseName))
		if err != nil {
			return fmt.Errorf("stat database: %w", err)
		}
		if databaseInfo.Mode().Perm() != 0o600 {
			return fmt.Errorf("database permissions are %04o, want 0600", databaseInfo.Mode().Perm())
		}
	}
	if err := a.database.Probe(ctx); err != nil {
		return fmt.Errorf("database probe: %w", err)
	}
	return nil
}

// tightenDatabasePermissions restricts DATA_DIR's database files to 0600:
// SQLite creates them with the process umask, and the file holds devices,
// credentials and release signatures. A sidecar that is not there yet is
// skipped; SQLite creates it after startup.
func tightenDatabasePermissions(dataDir string) error {
	for _, name := range databaseFiles {
		path := filepath.Join(dataDir, name)
		if err := os.Chmod(path, 0o600); err != nil {
			if os.IsNotExist(err) {
				continue
			}
			return fmt.Errorf("tighten %s: %w", name, err)
		}
	}
	return nil
}

func (a *App) templatePath() string {
	return filepath.Join(a.dataDir, templateName)
}

func trimName(s string) string { return strings.TrimSpace(s) }

func isBlank(s string) bool { return strings.TrimSpace(s) == "" }
