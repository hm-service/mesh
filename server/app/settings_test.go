package app

import (
	"context"
	"errors"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"mesh-server/app/publish"
	"mesh-server/builtin"
	"mesh-server/text"
)

// TestStateJSONIsIgnored pins the removal of the JSON import: DATA_DIR/state.json
// is not read at all, so a device or a release the admin deleted can never come
// back after a restart.
func TestStateJSONIsIgnored(t *testing.T) {
	dir := t.TempDir()
	const legacy = `
	{
	  "devices": [
	    {
	      "id": "d_old",
	      "name": "旧设备",
	      "device_id": "dev-old",
	      "pubkey": "pk",
	      "config_toml": "a = 1",
	      "config_hash": "aaaabbbbccccdddd"
	    }
	  ],
	  "settings": {
	    "app_version": "0.1.0",
	    "app_url": "https://example.invalid/old.tar.zst",
	    "app_hash": "0123456789abcdef"
	  }
	}`
	if err := os.WriteFile(filepath.Join(dir, "state.json"), []byte(legacy), 0o600); err != nil {
		t.Fatalf("write state.json: %v", err)
	}
	instance, err := Open(dir, Options{})
	if err != nil {
		t.Fatalf("Open() error: %v", err)
	}
	t.Cleanup(func() { _ = instance.Close() })

	devices, err := instance.ListDevices()
	if err != nil || len(devices) != 0 {
		t.Fatalf("devices = %+v, %v; want none", devices, err)
	}
	releases, err := instance.Releases()
	if err != nil || len(releases) != 0 {
		t.Fatalf("releases = %+v, %v; want none", releases, err)
	}
}

func TestPublishRefusesInternalAddresses(t *testing.T) {
	a := openTemp(t)
	err := a.Publish(context.Background(), PublishInput{
		Platform: "windows/amd64",
		Launcher: &LauncherPackage{
			URL: "http://127.0.0.1:9/mesh.exe",
			// 形状合法只为越过「签名格式」那一关，这个测试要测的是下载守卫。
			Signature: strings.Repeat("0", 128),
		},
	})
	var rejected *text.Error
	if !errors.As(err, &rejected) {
		t.Fatalf("publish of a loopback URL = %v, want a text error", err)
	}
	if !strings.Contains(rejected.Error(), "无法读取 launcherUrl") {
		t.Fatalf("message = %q, want the launcher slot named", rejected.Error())
	}
	if _, found, err := a.Release("windows/amd64"); err != nil || found {
		t.Fatalf("a rejected publish stored a slot: found %v, %v", found, err)
	}
}

// TestTemplateAndPublishHaveSeparateOutcomes pins the split: saving the template
// and publishing slots are two writes with their own outcomes, so a rejected
// publish leaves the template exactly as it was.
func TestTemplateAndPublishHaveSeparateOutcomes(t *testing.T) {
	a := openTemp(t)
	const custom = "hostname = \"custom\"\n"
	if err := a.SetTemplate(custom); err != nil {
		t.Fatalf("SetTemplate() error: %v", err)
	}
	err := a.Publish(context.Background(), PublishInput{
		Platform: "windows/amd64",
		Launcher: &LauncherPackage{
			URL:       "http://127.0.0.1:9/mesh.exe",
			Signature: strings.Repeat("0", 128),
		},
	})
	if err == nil {
		t.Fatal("Publish() of a loopback URL returned nil")
	}
	if got, err := a.TemplateTOML(); err != nil || got != custom {
		t.Fatalf("template after a rejected publish = %q, %v; want %q", got, err, custom)
	}
	if _, found, err := a.Release("windows/amd64"); err != nil || found {
		t.Fatalf("a rejected publish stored a slot: found %v, %v", found, err)
	}
}

// TestPublishStopsWhenTheRequestIsCancelled pins the cancellation propagation:
// 下载与校验共用请求 context，取消的发布在下载中途返回，且不写任何槽位。
func TestPublishStopsWhenTheRequestIsCancelled(t *testing.T) {
	instance, err := Open(t.TempDir(), Options{FetchClient: &http.Client{}})
	if err != nil {
		t.Fatalf("Open() error: %v", err)
	}
	t.Cleanup(func() { _ = instance.Close() })

	started := make(chan struct{})
	release := make(chan struct{})
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		close(started)
		<-release
	}))
	defer srv.Close()
	defer close(release)

	ctx, cancel := context.WithCancel(context.Background())
	done := make(chan error, 1)
	go func() {
		done <- instance.Publish(ctx, PublishInput{
			Platform: "windows/amd64",
			Launcher: &LauncherPackage{
				URL:       srv.URL + "/mesh.exe",
				Signature: strings.Repeat("0", 128),
			},
		})
	}()

	select {
	case <-started:
	case <-time.After(5 * time.Second):
		t.Fatal("the publish never started downloading")
	}
	cancel()
	select {
	case err := <-done:
		if !errors.Is(err, context.Canceled) {
			t.Fatalf("cancelled publish = %v, want context.Canceled", err)
		}
	case <-time.After(5 * time.Second):
		t.Fatal("the cancelled publish did not return")
	}
	if _, found, err := instance.Release("windows/amd64"); err != nil || found {
		t.Fatalf("a cancelled publish stored a slot: found %v, %v", found, err)
	}
}

// TestSecondPublishIsRefusedWhileTheFirstRuns pins the verification budget as a
// per-request bound: 一次发布占一份额度，并发的第二次请求拿到 ErrBusy（管理面因此
// 回答可重试的容量状态），第一次结束之后额度归还。
func TestSecondPublishIsRefusedWhileTheFirstRuns(t *testing.T) {
	instance, err := Open(t.TempDir(), Options{FetchClient: &http.Client{}})
	if err != nil {
		t.Fatalf("Open() error: %v", err)
	}
	t.Cleanup(func() { _ = instance.Close() })

	started := make(chan struct{})
	release := make(chan struct{})
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		select {
		case <-started:
		default:
			close(started)
		}
		<-release
	}))
	defer srv.Close()

	first := make(chan error, 1)
	go func() {
		first <- instance.Publish(context.Background(), PublishInput{
			Platform: "windows/amd64",
			Launcher: &LauncherPackage{URL: srv.URL + "/mesh.exe", Signature: strings.Repeat("0", 128)},
		})
	}()
	select {
	case <-started:
	case <-time.After(5 * time.Second):
		t.Fatal("the first publish never started downloading")
	}
	err = instance.Publish(context.Background(), PublishInput{
		Platform: "linux/amd64",
		Launcher: &LauncherPackage{URL: srv.URL + "/mesh.exe", Signature: strings.Repeat("0", 128)},
	})
	if !errors.Is(err, publish.ErrBusy) {
		t.Fatalf("a second concurrent publish = %v, want publish.ErrBusy", err)
	}
	close(release)
	select {
	case <-first: //nolint:errcheck // 只等第一次发布返回，结果不参与本测试的断言
	case <-time.After(5 * time.Second):
		t.Fatal("the first publish did not return")
	}
	// 额度归还：下一次发布不再因为容量被拒。
	err = instance.Publish(context.Background(), PublishInput{
		Platform: "linux/amd64",
		Launcher: &LauncherPackage{URL: srv.URL + "/mesh.exe", Signature: strings.Repeat("0", 128)},
	})
	if errors.Is(err, publish.ErrBusy) {
		t.Fatal("the verification budget was not released")
	}
}

// TestSetTemplateBlankRestoresBuiltin pins the single representation of "no
// custom template": a blank save deletes the file, and the effective template is
// the embedded one.
func TestSetTemplateBlankRestoresBuiltin(t *testing.T) {
	a := openTemp(t)
	if err := a.SetTemplate("hostname = \"custom\"\n"); err != nil {
		t.Fatalf("SetTemplate() error: %v", err)
	}
	if err := a.SetTemplate("  \n\t\n"); err != nil {
		t.Fatalf("SetTemplate() with a blank value: %v", err)
	}
	if got, err := a.TemplateTOML(); err != nil || got != builtin.DefaultTemplate() {
		t.Fatalf("template after a blank save = %q, %v; want the embedded one", got, err)
	}
	if _, err := os.Stat(filepath.Join(a.dataDir, templateName)); !os.IsNotExist(err) {
		t.Fatalf("blank save left the file behind: %v", err)
	}
}
