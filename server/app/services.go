package app

import (
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"net"
	"net/url"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"unicode/utf8"

	"mesh-server/text"
)

// servicesName 是服务清单在 DATA_DIR 下的文件名（contract/server.md「服务清单」）。
const servicesName = "services.json"

// 清单的两条上限：条数与序列化后的字节数，都在写入时校验。
const (
	maxServiceCount  = 100
	maxServicesBytes = 64 << 10
)

// 单条服务的字段上限。id 按字节，其余按字符。
const (
	maxServiceIDBytes       = 32
	maxServiceNameRunes     = 64
	maxServiceCategoryRunes = 32
	maxServiceAddressRunes  = 512
)

// 协议与动作的取值。
const (
	protocolTCP    = "tcp"
	protocolA2S    = "a2s"
	protocolQuake3 = "quake3"
	protocolHTTP   = "http"

	actionCopy = "copy"
	actionOpen = "open"
)

// ServiceGroup 是清单里的一组服务。组的顺序与组内条目的顺序就是展示顺序，服务端不重排；
// 分类只由组名表达，条目上不再带 category。
type ServiceGroup struct {
	Category string    `json:"category"`
	Services []Service `json:"services"`
}

// Service 是清单里的一条服务。字段顺序就是规范序列化的顺序，hash 因此只由内容决定。
type Service struct {
	ID       string `json:"id"`
	Name     string `json:"name"`
	Protocol string `json:"protocol"`
	Address  string `json:"address"`
	Action   string `json:"action"`
}

// ServicesSnapshot 是一份清单与它的 hash。没有清单时 Hash 是空串、Groups 是空切片。
type ServicesSnapshot struct {
	Hash   string
	Groups []ServiceGroup
}

// servicesFile 是 services.json 的磁盘形状；客户端收到的 update.services 与它同构。
type servicesFile struct {
	Groups []ServiceGroup `json:"groups"`
}

// loadServices 读 DATA_DIR/services.json。文件不存在表示没有清单；存在但读不出来或
// 解析失败是启动失败，不回退到空清单（contract/server.md「服务清单」）。
func loadServices(dataDir string) (ServicesSnapshot, error) {
	raw, err := os.ReadFile(filepath.Join(dataDir, servicesName))
	if errors.Is(err, os.ErrNotExist) {
		return ServicesSnapshot{Groups: []ServiceGroup{}}, nil
	}
	if err != nil {
		return ServicesSnapshot{}, fmt.Errorf("read %s: %w", servicesName, err)
	}
	var file servicesFile
	if err := json.Unmarshal(raw, &file); err != nil {
		return ServicesSnapshot{}, fmt.Errorf("parse %s: %w", servicesName, err)
	}
	groups, err := normalizeGroups(file.Groups)
	if err != nil {
		return ServicesSnapshot{}, fmt.Errorf("%s: %w", servicesName, err)
	}
	return snapshotOf(groups)
}

// Services 返回当前清单的一份拷贝。
func (a *App) Services() ServicesSnapshot {
	a.servicesMu.RLock()
	defer a.servicesMu.RUnlock()
	out := ServicesSnapshot{Hash: a.services.Hash, Groups: make([]ServiceGroup, len(a.services.Groups))}
	for i, group := range a.services.Groups {
		out.Groups[i] = ServiceGroup{Category: group.Category, Services: append([]Service(nil), group.Services...)}
	}
	return out
}

// SetServices 校验并整体替换清单：空数组删除文件、回「没有清单」，其余原子写回。
// 文件与内存互为镜像，失败时两边都不变。
func (a *App) SetServices(in []ServiceGroup) (ServicesSnapshot, error) {
	groups, err := normalizeGroups(in)
	if err != nil {
		return ServicesSnapshot{}, err
	}
	snapshot, err := snapshotOf(groups)
	if err != nil {
		return ServicesSnapshot{}, err
	}
	a.servicesMu.Lock()
	defer a.servicesMu.Unlock()
	if len(groups) == 0 {
		if err := os.Remove(a.servicesPath()); err != nil && !errors.Is(err, os.ErrNotExist) {
			return ServicesSnapshot{}, fmt.Errorf("remove %s: %w", servicesName, err)
		}
	} else {
		raw, err := json.MarshalIndent(servicesFile{Groups: groups}, "", "  ")
		if err != nil {
			return ServicesSnapshot{}, fmt.Errorf("encode services: %w", err)
		}
		staged, err := stageFile(a.servicesPath(), append(raw, '\n'))
		if err != nil {
			return ServicesSnapshot{}, err
		}
		defer staged.Abort()
		if err := staged.Commit(); err != nil {
			return ServicesSnapshot{}, err
		}
	}
	a.services = snapshot
	return snapshot, nil
}

// servicesPath 是清单文件的路径。
func (a *App) servicesPath() string {
	return filepath.Join(a.dataDir, servicesName)
}

// snapshotOf 计算清单的 hash。空清单的 hash 是空串：下发空数组即让客户端清空。
func snapshotOf(groups []ServiceGroup) (ServicesSnapshot, error) {
	if len(groups) == 0 {
		return ServicesSnapshot{Groups: []ServiceGroup{}}, nil
	}
	raw, err := json.Marshal(servicesFile{Groups: groups})
	if err != nil {
		return ServicesSnapshot{}, fmt.Errorf("encode services: %w", err)
	}
	if len(raw) > maxServicesBytes {
		return ServicesSnapshot{}, invalid(text.Get(text.AppServicesTooLarge))
	}
	sum := sha256.Sum256(raw)
	return ServicesSnapshot{Hash: hex.EncodeToString(sum[:])[:16], Groups: groups}, nil
}

// normalizeGroups 校验并规范化整份清单。失败时指出第几组、第几条与原因：管理员要能
// 直接改到那一行，而不是收到一句「清单不合法」。
func normalizeGroups(in []ServiceGroup) ([]ServiceGroup, error) {
	out := make([]ServiceGroup, 0, len(in))
	seenCategories := make(map[string]struct{}, len(in))
	seenIDs := make(map[string]struct{})
	total := 0
	for i, raw := range in {
		category := strings.TrimSpace(raw.Category)
		if n := utf8.RuneCountInString(category); n == 0 || n > maxServiceCategoryRunes {
			return nil, invalid(text.Format(text.AppServiceGroupInvalid, i+1, text.Get(text.AppServiceCategoryInvalid)))
		}
		if _, duplicate := seenCategories[category]; duplicate {
			return nil, invalid(text.Format(text.AppServiceGroupInvalid, i+1, text.Get(text.AppServiceCategoryDuplicate)))
		}
		seenCategories[category] = struct{}{}
		if len(raw.Services) == 0 {
			return nil, invalid(text.Format(text.AppServiceGroupInvalid, i+1, text.Get(text.AppServiceGroupEmpty)))
		}
		if total += len(raw.Services); total > maxServiceCount {
			return nil, invalid(text.Get(text.AppServicesTooMany))
		}
		services := make([]Service, 0, len(raw.Services))
		for j, item := range raw.Services {
			service, err := normalizeService(item)
			if err != nil {
				return nil, invalid(text.Format(text.AppServiceInvalid, i+1, j+1, err.Error()))
			}
			if _, duplicate := seenIDs[service.ID]; duplicate {
				return nil, invalid(text.Format(text.AppServiceInvalid, i+1, j+1, text.Get(text.AppServiceIDDuplicate)))
			}
			seenIDs[service.ID] = struct{}{}
			services = append(services, service)
		}
		out = append(out, ServiceGroup{Category: category, Services: services})
	}
	return out, nil
}

// normalizeService 去空白并校验一条服务。
func normalizeService(in Service) (Service, error) {
	in.ID = strings.TrimSpace(in.ID)
	if !validServiceID(in.ID) {
		return Service{}, invalid(text.Get(text.AppServiceIDInvalid))
	}
	in.Name = strings.TrimSpace(in.Name)
	if utf8.RuneCountInString(in.Name) == 0 || utf8.RuneCountInString(in.Name) > maxServiceNameRunes {
		return Service{}, invalid(text.Get(text.AppServiceNameInvalid))
	}
	in.Address = strings.TrimSpace(in.Address)
	switch in.Protocol {
	case protocolTCP, protocolA2S, protocolQuake3:
		if !validHostPort(in.Address) {
			return Service{}, invalid(text.Get(text.AppServiceAddressInvalid))
		}
	case protocolHTTP:
		if !validHTTPAddress(in.Address) {
			return Service{}, invalid(text.Get(text.AppServiceAddressInvalid))
		}
	default:
		return Service{}, invalid(text.Get(text.AppServiceProtocolInvalid))
	}
	if in.Action != actionCopy && in.Action != actionOpen {
		return Service{}, invalid(text.Get(text.AppServiceActionInvalid))
	}
	return in, nil
}

// validServiceID 检查 id：1–32 字节，只含小写字母、数字与连字符。
func validServiceID(id string) bool {
	if len(id) == 0 || len(id) > maxServiceIDBytes {
		return false
	}
	for i := 0; i < len(id); i++ {
		c := id[i]
		if (c < 'a' || c > 'z') && (c < '0' || c > '9') && c != '-' {
			return false
		}
	}
	return true
}

// validHostPort 检查 tcp/a2s/quake3 的地址：IPv4 或域名加端口。
func validHostPort(address string) bool {
	host, port, err := net.SplitHostPort(address)
	if err != nil || host == "" || len(host) > 253 {
		return false
	}
	if ip := net.ParseIP(host); ip != nil {
		if ip.To4() == nil {
			return false
		}
	} else if !validHostname(host) {
		return false
	}
	number, err := strconv.Atoi(port)
	return err == nil && number >= 1 && number <= 65535
}

// validHostname 检查域名的形状：按点分段，每段非空、不超过 63 字节、不以连字符开头
// 或结尾，字符集是字母、数字与连字符。
func validHostname(host string) bool {
	for _, label := range strings.Split(host, ".") {
		if label == "" || len(label) > 63 {
			return false
		}
		if label[0] == '-' || label[len(label)-1] == '-' {
			return false
		}
		for i := 0; i < len(label); i++ {
			c := label[i]
			if (c < 'a' || c > 'z') && (c < 'A' || c > 'Z') && (c < '0' || c > '9') && c != '-' {
				return false
			}
		}
	}
	return true
}

// validHTTPAddress 检查 http 服务的地址：http(s) URL，带主机名，长度不超过上限。
func validHTTPAddress(address string) bool {
	if utf8.RuneCountInString(address) > maxServiceAddressRunes {
		return false
	}
	parsed, err := url.Parse(address)
	if err != nil {
		return false
	}
	if parsed.Scheme != "http" && parsed.Scheme != "https" {
		return false
	}
	return parsed.Host != ""
}
