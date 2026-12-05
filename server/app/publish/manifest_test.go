package publish

import (
	"archive/tar"
	"bytes"
	"context"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"strings"
	"testing"

	"github.com/klauspost/compress/zstd"

	"mesh-server/text"
)

// archive packs count empty members into a tar.zst, with no manifest at all.
func archive(t *testing.T, count int) []byte {
	t.Helper()
	var buf bytes.Buffer
	zw, err := zstd.NewWriter(&buf)
	if err != nil {
		t.Fatalf("zstd writer: %v", err)
	}
	tw := tar.NewWriter(zw)
	for i := 0; i < count; i++ {
		body := []byte("x")
		hdr := &tar.Header{Name: fmt.Sprintf("file-%d", i), Mode: 0o644, Size: int64(len(body))}
		if err := tw.WriteHeader(hdr); err != nil {
			t.Fatalf("tar header %d: %v", i, err)
		}
		if _, err := tw.Write(body); err != nil {
			t.Fatalf("tar body %d: %v", i, err)
		}
	}
	if err := tw.Close(); err != nil {
		t.Fatalf("tar close: %v", err)
	}
	if err := zw.Close(); err != nil {
		t.Fatalf("zstd close: %v", err)
	}
	return buf.Bytes()
}

// digest is the full sha256 a manifest lists for one file.
func digest(body []byte) string {
	sum := sha256.Sum256(body)
	return hex.EncodeToString(sum[:])
}

// tarEntry is one member of a test package. A map would do for most cases, but
// the duplicate-name case needs the same member twice.
type tarEntry struct {
	name string
	body []byte
}

func tarPackage(t *testing.T, entries ...tarEntry) []byte {
	t.Helper()
	var buf bytes.Buffer
	zw, err := zstd.NewWriter(&buf)
	if err != nil {
		t.Fatalf("zstd writer: %v", err)
	}
	tw := tar.NewWriter(zw)
	for _, entry := range entries {
		hdr := &tar.Header{Name: entry.name, Mode: 0o644, Size: int64(len(entry.body))}
		if err := tw.WriteHeader(hdr); err != nil {
			t.Fatalf("tar header %s: %v", entry.name, err)
		}
		if _, err := tw.Write(entry.body); err != nil {
			t.Fatalf("tar body %s: %v", entry.name, err)
		}
	}
	if err := tw.Close(); err != nil {
		t.Fatalf("tar close: %v", err)
	}
	if err := zw.Close(); err != nil {
		t.Fatalf("zstd close: %v", err)
	}
	return buf.Bytes()
}

// manifestText is one version.json body. An empty signature leaves the field out,
// the way a package built without -manifest is.
func manifestText(t *testing.T, version string, files map[string]string, signature string) []byte {
	t.Helper()
	doc := map[string]any{
		"version":  version,
		"slot":     "client",
		"platform": "windows/amd64",
		"files":    files,
	}
	if signature != "" {
		doc["signature"] = signature
	}
	body, err := json.Marshal(doc)
	if err != nil {
		t.Fatalf("marshal version.json: %v", err)
	}
	return body
}

// TestReadPackageManifestStopsOnACancelledRequest pins the cancellation check in
// the unpacking loop: 请求已经结束时不再把整个包解压完、算完摘要。
func TestReadPackageManifestStopsOnACancelledRequest(t *testing.T) {
	client := []byte("client build")
	files := map[string]string{"mesh-client.exe": digest(client)}
	pkg := tarPackage(t,
		tarEntry{"mesh-client.exe", client},
		tarEntry{"version.json", manifestText(t, "2026.11.28-1", files, strings.Repeat("ab", 64))},
	)
	ctx, cancel := context.WithCancel(t.Context())
	cancel()
	if _, err := readPackageManifest(ctx, bytes.NewReader(pkg)); !errors.Is(err, context.Canceled) {
		t.Fatalf("readPackageManifest() with a cancelled request = %v, want context.Canceled", err)
	}
}

// TestReadPackageManifestVerifiesTheFileSet pins the publish preflight: the
// archive and its manifest must describe the same file set. Reading only the
// manifest would accept a package the launcher refuses to install, and that
// failure would only show up on every device.
func TestReadPackageManifestVerifiesTheFileSet(t *testing.T) {
	client := []byte("client build")
	kernel := []byte("core")
	files := map[string]string{
		"mesh-client.exe":   digest(client),
		"easytier-core.exe": digest(kernel),
	}
	listed := tarEntry{"version.json", manifestText(t, "2026.11.28-1", files, strings.Repeat("ab", 64))}

	// 正常包：清单与归档同一个集合，签名原样带出来。
	good := tarPackage(t,
		tarEntry{"mesh-client.exe", client},
		tarEntry{"easytier-core.exe", kernel},
		listed,
	)
	manifest, err := readPackageManifest(t.Context(), bytes.NewReader(good))
	if err != nil {
		t.Fatalf("a matching package was rejected: %v", err)
	}
	if manifest.Version != "2026.11.28-1" || manifest.Signature != strings.Repeat("ab", 64) {
		t.Fatalf("manifest = %+v, want the version and signature from the package", manifest)
	}

	cases := []struct {
		name string
		pkg  []byte
		want string
	}{
		{
			name: "listed file missing",
			pkg: tarPackage(t,
				tarEntry{"mesh-client.exe", client},
				listed,
			),
			want: "缺少清单列出的 easytier-core.exe",
		},
		{
			name: "digest does not match",
			pkg: tarPackage(t,
				tarEntry{"mesh-client.exe", []byte("evil")},
				tarEntry{"easytier-core.exe", kernel},
				listed,
			),
			want: "mesh-client.exe 的摘要与清单不符",
		},
		{
			name: "file the manifest does not list",
			pkg: tarPackage(t,
				tarEntry{"mesh-client.exe", client},
				tarEntry{"easytier-core.exe", kernel},
				tarEntry{"wintun.dll", []byte("dll")},
				listed,
			),
			want: "多出清单外的文件 wintun.dll",
		},
		{
			name: "unnormalised member name",
			pkg: tarPackage(t,
				tarEntry{"./mesh-client.exe", client},
				tarEntry{"easytier-core.exe", kernel},
				listed,
			),
			want: "多出清单外的文件 ./mesh-client.exe",
		},
		{
			name: "member carried twice",
			pkg: tarPackage(t,
				tarEntry{"mesh-client.exe", client},
				tarEntry{"mesh-client.exe", client},
				tarEntry{"easytier-core.exe", kernel},
				listed,
			),
			want: "包内 mesh-client.exe 出现多次",
		},
		{
			name: "manifest carried twice",
			pkg: tarPackage(t,
				tarEntry{"mesh-client.exe", client},
				tarEntry{"easytier-core.exe", kernel},
				listed,
				listed,
			),
			want: "包内 version.json 出现多次",
		},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			_, err := readPackageManifest(t.Context(), bytes.NewReader(tc.pkg))
			if err == nil {
				t.Fatalf("%s: accepted", tc.name)
			}
			if !strings.Contains(err.Error(), tc.want) {
				t.Fatalf("error = %q, want it to contain %q", err, tc.want)
			}
		})
	}

	// 截断的归档同样在这里失败：扫到结尾才能证明归档完整。
	if _, err := readPackageManifest(t.Context(), bytes.NewReader(good[:len(good)/2])); err == nil {
		t.Fatal("a truncated package was accepted")
	}
}

// TestPackageWorkIsBounded pins the budgets a package without a manifest cannot
// exceed: scanning the whole archive is the worst case, so the entry count and
// the declared size both stop it.
func TestPackageWorkIsBounded(t *testing.T) {
	// 刚好到上限：不是「条目太多」，而是「没有 version.json」。
	_, err := readPackageManifest(t.Context(), bytes.NewReader(archive(t, maxPackageEntries)))
	want := text.Format(text.AppManifestMissing, manifestName)
	if err == nil || err.Error() != want {
		t.Fatalf("a package at the entry limit = %v, want %q", err, want)
	}

	_, err = readPackageManifest(t.Context(), bytes.NewReader(archive(t, maxPackageEntries+1)))
	want = text.Format(text.AppPackageTooManyEntries, maxPackageEntries)
	if err == nil || err.Error() != want {
		t.Fatalf("a package over the entry limit = %v, want %q", err, want)
	}
}

// typedEntry packs one member with the tar type it claims. tarPackage always
// writes regular files; this one is for the members that are not.
type typedEntry struct {
	name string
	body []byte
	kind byte
}

func typedPackage(t *testing.T, entries ...typedEntry) []byte {
	t.Helper()
	var buf bytes.Buffer
	zw, err := zstd.NewWriter(&buf)
	if err != nil {
		t.Fatalf("zstd writer: %v", err)
	}
	tw := tar.NewWriter(zw)
	for _, entry := range entries {
		hdr := &tar.Header{Name: entry.name, Mode: 0o644, Typeflag: entry.kind}
		switch entry.kind {
		case tar.TypeReg:
			hdr.Size = int64(len(entry.body))
		case tar.TypeSymlink:
			hdr.Linkname = "mesh-client.exe"
		case tar.TypeDir:
			hdr.Mode = 0o755
		}
		if err := tw.WriteHeader(hdr); err != nil {
			t.Fatalf("tar header %s: %v", entry.name, err)
		}
		if hdr.Size > 0 {
			if _, err := tw.Write(entry.body); err != nil {
				t.Fatalf("tar body %s: %v", entry.name, err)
			}
		}
	}
	if err := tw.Close(); err != nil {
		t.Fatalf("tar close: %v", err)
	}
	if err := zw.Close(); err != nil {
		t.Fatalf("zstd close: %v", err)
	}
	return buf.Bytes()
}

// TestPackageMembersMustBeRegularFiles pins the launcher's structural rule: a
// symlink, a directory or a device node is refused before a release row exists,
// because the launcher refuses to unpack it. The rest of each package is a file
// set its manifest accepts, so the member type is the only thing that can
// reject it.
func TestPackageMembersMustBeRegularFiles(t *testing.T) {
	client := []byte("client build")
	listed := tarEntry{"version.json", manifestText(t, "2026.11.28-1", map[string]string{
		"mesh-client.exe": digest(client),
	}, strings.Repeat("ab", 64))}
	members := []struct {
		name   string
		member string
		kind   byte
	}{
		{"symlink", "link", tar.TypeSymlink},
		{"directory", "sub/", tar.TypeDir},
		{"character device", "dev", tar.TypeChar},
	}
	for _, member := range members {
		t.Run(member.name, func(t *testing.T) {
			pkg := typedPackage(t,
				typedEntry{"mesh-client.exe", client, tar.TypeReg},
				typedEntry{member.member, nil, member.kind},
				typedEntry{"version.json", listed.body, tar.TypeReg},
			)
			_, err := readPackageManifest(t.Context(), bytes.NewReader(pkg))
			want := text.Format(text.AppPackageFileNotRegular, member.member)
			if err == nil || err.Error() != want {
				t.Fatalf("error = %v, want %q", err, want)
			}
		})
	}
}

// headerOnlyPackage packs one member header that declares size bytes and no
// body: the publish reads the declared size from the header, so the budget can
// be judged without producing that many bytes.
func headerOnlyPackage(t *testing.T, name string, size int64) []byte {
	t.Helper()
	var buf bytes.Buffer
	zw, err := zstd.NewWriter(&buf)
	if err != nil {
		t.Fatalf("zstd writer: %v", err)
	}
	tw := tar.NewWriter(zw)
	if err := tw.WriteHeader(&tar.Header{Name: name, Mode: 0o644, Size: size, Typeflag: tar.TypeReg}); err != nil {
		t.Fatalf("tar header: %v", err)
	}
	// 不解完这条成员：解压流到此为止，控制面读到成员头就该拒绝。
	if err := zw.Close(); err != nil {
		t.Fatalf("zstd close: %v", err)
	}
	return buf.Bytes()
}

// TestPackageDeclaredSizeIsBoundedByTheLauncherBudget pins the unpacked budget
// to the number the launcher enforces: a package declaring more than 256 MiB is
// refused from the member header alone, before any release row is written.
func TestPackageDeclaredSizeIsBoundedByTheLauncherBudget(t *testing.T) {
	pkg := headerOnlyPackage(t, "mesh-client.exe", 256<<20+1)
	_, err := readPackageManifest(t.Context(), bytes.NewReader(pkg))
	if err == nil {
		t.Fatal("a package declaring more than 256 MiB was accepted")
	}
	if !strings.Contains(err.Error(), "268435456") {
		t.Fatalf("error = %q, want the 256 MiB unpacked budget named", err)
	}
}
