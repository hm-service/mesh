package app

import (
	"os"
	"path/filepath"
	"reflect"
	"strconv"
	"strings"
	"testing"
)

func servicesExample() []ServiceGroup {
	return []ServiceGroup{
		{Category: "游戏服务器", Services: []Service{
			{ID: "csgo", Name: "CSGO", Protocol: "a2s", Address: "10.0.0.9:27015", Action: "copy"},
		}},
		{Category: "网站", Services: []Service{
			{ID: "mcskin", Name: "MC 皮肤", Protocol: "http", Address: "https://example.com/", Action: "open"},
		}},
	}
}

func serviceCount(groups []ServiceGroup) int {
	total := 0
	for _, group := range groups {
		total += len(group.Services)
	}
	return total
}

// serviceGroupOf 把一组服务包进一个固定分类，测试里只关心条目本身。
func serviceGroupOf(services ...Service) ServiceGroup {
	return ServiceGroup{Category: "游戏服务器", Services: services}
}

// TestServicesRoundTrip 覆盖文件与内存互为镜像：保存后重新打开仍读到同一份，
// 空数组删除文件并回到「没有清单」。
func TestServicesRoundTrip(t *testing.T) {
	dir := t.TempDir()
	first, err := Open(dir, Options{})
	if err != nil {
		t.Fatalf("Open() error: %v", err)
	}
	if empty := first.Services(); empty.Hash != "" || len(empty.Groups) != 0 {
		t.Fatalf("new app has services %+v, want none", empty)
	}
	saved, err := first.SetServices(servicesExample())
	if err != nil {
		t.Fatalf("SetServices() error: %v", err)
	}
	if saved.Hash == "" {
		t.Fatal("saved snapshot has an empty hash")
	}
	if len(saved.Groups) != 2 || saved.Groups[0].Category != "游戏服务器" || serviceCount(saved.Groups) != 2 {
		t.Fatalf("saved groups = %+v", saved.Groups)
	}
	if _, err := os.Stat(filepath.Join(dir, servicesName)); err != nil {
		t.Fatalf("services file missing: %v", err)
	}
	if err := first.Close(); err != nil {
		t.Fatalf("Close() error: %v", err)
	}

	second, err := Open(dir, Options{})
	if err != nil {
		t.Fatalf("reopen error: %v", err)
	}
	t.Cleanup(func() { _ = second.Close() })
	reloaded := second.Services()
	if reloaded.Hash != saved.Hash {
		t.Fatalf("hash after reload = %q, want %q", reloaded.Hash, saved.Hash)
	}
	if !reflect.DeepEqual(reloaded.Groups, saved.Groups) {
		t.Fatalf("groups after reload = %+v, want %+v", reloaded.Groups, saved.Groups)
	}

	if _, err := second.SetServices(nil); err != nil {
		t.Fatalf("clear services: %v", err)
	}
	if _, err := os.Stat(filepath.Join(dir, servicesName)); !os.IsNotExist(err) {
		t.Fatalf("services file still exists after clearing: %v", err)
	}
	if cleared := second.Services(); cleared.Hash != "" || len(cleared.Groups) != 0 {
		t.Fatalf("cleared services = %+v", cleared)
	}
}

// TestServicesHashIsStable pins the property the heartbeat relies on: the same
// list always hashes the same, and a changed list does not. 分组顺序也是内容：
// 换个组序就是另一份清单。
func TestServicesHashIsStable(t *testing.T) {
	one, err := snapshotOf(servicesExample())
	if err != nil {
		t.Fatalf("snapshotOf() error: %v", err)
	}
	two, err := snapshotOf(servicesExample())
	if err != nil {
		t.Fatalf("snapshotOf() error: %v", err)
	}
	if one.Hash != two.Hash {
		t.Fatalf("same list hashed %q and %q", one.Hash, two.Hash)
	}
	if len(one.Hash) != 16 {
		t.Fatalf("hash = %q, want 16 hex characters", one.Hash)
	}
	changed := servicesExample()
	changed[0].Services[0].Name = "CSGO 2"
	three, err := snapshotOf(changed)
	if err != nil {
		t.Fatalf("snapshotOf() error: %v", err)
	}
	if three.Hash == one.Hash {
		t.Fatal("a changed name kept the same hash")
	}
	reordered := servicesExample()
	reordered[0], reordered[1] = reordered[1], reordered[0]
	four, err := snapshotOf(reordered)
	if err != nil {
		t.Fatalf("snapshotOf() error: %v", err)
	}
	if four.Hash == one.Hash {
		t.Fatal("a reordered list kept the same hash")
	}
}

// TestLoadServicesRejectsBrokenFile：文件存在但读不出来或解析失败是启动失败，
// 不回退到空清单。
func TestLoadServicesRejectsBrokenFile(t *testing.T) {
	dir := t.TempDir()
	path := filepath.Join(dir, servicesName)
	if err := os.WriteFile(path, []byte("{not json"), 0o600); err != nil {
		t.Fatalf("write: %v", err)
	}
	if _, err := Open(dir, Options{}); err == nil {
		t.Fatal("Open() accepted an unparsable services file")
	}

	bad := []byte(`{"groups":[{"category":"游戏","services":[{"id":"x","name":"n","protocol":"udp","address":"1.2.3.4:1","action":"copy"}]}]}`)
	if err := os.WriteFile(path, bad, 0o600); err != nil {
		t.Fatalf("write: %v", err)
	}
	if _, err := Open(dir, Options{}); err == nil {
		t.Fatal("Open() accepted an invalid service")
	}

	emptyGroup := []byte(`{"groups":[{"category":"游戏","services":[]}]}`)
	if err := os.WriteFile(path, emptyGroup, 0o600); err != nil {
		t.Fatalf("write: %v", err)
	}
	if _, err := Open(dir, Options{}); err == nil {
		t.Fatal("Open() accepted an empty group")
	}
}

func TestNormalizeGroups(t *testing.T) {
	valid := Service{ID: "a", Name: "n", Protocol: "tcp", Address: "10.0.0.1:1", Action: "copy"}

	trimmed := valid
	trimmed.Name = "  padded  "
	padded := serviceGroupOf(trimmed)
	padded.Category = "  游戏  "
	got, err := normalizeGroups([]ServiceGroup{padded})
	if err != nil || got[0].Category != "游戏" || got[0].Services[0].Name != "padded" {
		t.Fatalf("trim = %+v, %v", got, err)
	}

	cases := []struct {
		name   string
		mutate func(*Service)
		want   string
	}{
		{"id shape", func(s *Service) { s.ID = "Up per" }, "id 必须是"},
		{"id empty", func(s *Service) { s.ID = "" }, "id 必须是"},
		{"name empty", func(s *Service) { s.Name = " " }, "名称不能为空"},
		{"name too long", func(s *Service) { s.Name = strings.Repeat("名", maxServiceNameRunes+1) }, "名称不能为空"},
		{"protocol", func(s *Service) { s.Protocol = "udp" }, "协议必须是"},
		{"address no port", func(s *Service) { s.Address = "10.0.0.1" }, "地址格式不对"},
		{"address port range", func(s *Service) { s.Address = "10.0.0.1:0" }, "地址格式不对"},
		{"address scheme", func(s *Service) { s.Protocol = "http"; s.Address = "ftp://example.com/" }, "地址格式不对"},
		{"address no host", func(s *Service) { s.Protocol = "http"; s.Address = "https://" }, "地址格式不对"},
		{"action", func(s *Service) { s.Action = "tap" }, "action 必须是"},
	}
	for _, test := range cases {
		t.Run(test.name, func(t *testing.T) {
			service := valid
			test.mutate(&service)
			_, err := normalizeGroups([]ServiceGroup{serviceGroupOf(service)})
			if err == nil {
				t.Fatalf("normalize(%+v) accepted it", service)
			}
			if !strings.Contains(err.Error(), test.want) {
				t.Fatalf("message = %q, want %q", err.Error(), test.want)
			}
			// 原因之外还要指出位置：第几组第几条。
			if !strings.Contains(err.Error(), "第 1 组第 1 条") {
				t.Fatalf("message = %q, want the group and entry position", err.Error())
			}
		})
	}

	other := Service{ID: "b", Name: "n", Protocol: "tcp", Address: "10.0.0.1:1", Action: "copy"}
	groupCases := []struct {
		name   string
		groups []ServiceGroup
		want   string
	}{
		{"category empty", []ServiceGroup{{Category: " ", Services: []Service{valid}}}, "分类名不能为空"},
		{"category too long", []ServiceGroup{{Category: strings.Repeat("分", maxServiceCategoryRunes+1), Services: []Service{valid}}}, "分类名不能为空"},
		{
			"category duplicated",
			[]ServiceGroup{{Category: "游戏", Services: []Service{valid}}, {Category: " 游戏 ", Services: []Service{other}}},
			"分类名重复",
		},
		{"services empty", []ServiceGroup{{Category: "游戏", Services: []Service{}}}, "services 至少要有 1 条"},
	}
	for _, test := range groupCases {
		t.Run(test.name, func(t *testing.T) {
			_, err := normalizeGroups(test.groups)
			if err == nil || !strings.Contains(err.Error(), test.want) {
				t.Fatalf("normalize(%+v) = %v, want %q", test.groups, err, test.want)
			}
		})
	}

	// id 跨组唯一。
	duplicate := []ServiceGroup{
		{Category: "甲", Services: []Service{valid}},
		{Category: "乙", Services: []Service{valid}},
	}
	if _, err := normalizeGroups(duplicate); err == nil || !strings.Contains(err.Error(), "id 重复") {
		t.Fatalf("duplicate ids across groups = %v, want a duplicate-id error", err)
	}

	many := make([]Service, 0, maxServiceCount+1)
	for i := 0; i <= maxServiceCount; i++ {
		many = append(many, Service{ID: "s" + strconv.Itoa(i), Name: "n", Protocol: "tcp", Address: "10.0.0.1:1", Action: "copy"})
	}
	if _, err := normalizeGroups([]ServiceGroup{serviceGroupOf(many...)}); err == nil {
		t.Fatalf("normalize accepted %d services", len(many))
	}
}
