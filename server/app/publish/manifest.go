package publish

import (
	"archive/tar"
	"context"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"path"
	"sort"
	"strings"

	"github.com/klauspost/compress/zstd"

	"mesh-server/text"
)

const (
	// manifestName is version.json, the manifest at the root of a client
	// package: the archive root is the content of bin/, so it sits next to the
	// binaries (build/release.ps1). It is the only place a package states its own
	// version, and publishing takes the published version from it.
	manifestName = "version.json"

	// maxManifestBytes bounds version.json: it lists one digest per file.
	maxManifestBytes = 64 << 10
	// maxUnpackedBytes bounds what one package may declare after decompression.
	// 与启动器同一组预算（contract/updates.md「启动器侧的预算」）：客户端包解出
	// 来约 11 MiB，256 MiB 足够宽，也不会让一个 200 MB 的压缩包要求几个 GB 的
	// 解压输出。控制面越过的每一条上限，都是目标端会拒绝安装的包。
	maxUnpackedBytes = 256 << 20
	// maxPackageEntries bounds the archive members. A client bin/ has six; the
	// launcher stops at 1024, so the publish stops there too.
	maxPackageEntries = 1024
	// decoderMaxWindow / decoderMaxMemory bound the decompressor itself: the
	// window decides how much match history it may allocate, independent of how
	// many bytes it finally produces. 我们的包用 -19 打，窗口只有几 MB。
	decoderMaxWindow = 32 << 20
	decoderMaxMemory = 64 << 20
)

// packageManifest is the version.json a client package carries at its root. The
// fields are exactly the ones signing.ValidateManifest judges, plus the signature
// the client launcher verifies before installing; this type only carries them
// from the archive to those rules.
type packageManifest struct {
	Version   string            `json:"version"`
	Slot      string            `json:"slot"`
	Platform  string            `json:"platform"`
	Files     map[string]string `json:"files"`
	Signature string            `json:"signature"`
}

// readPackageManifest returns the version.json manifest of a tar.zst client
// package after checking that the archive and that manifest describe the same
// file set: every listed file present with the listed digest, no member the
// manifest does not list, no name carried twice. A package without a manifest,
// with one that cannot be parsed, or with a mismatched file set is rejected
// here; whether the manifest's fields are legal is signing.ValidateManifest's
// question, so this function does not judge any field.
//
// ctx 覆盖这个循环：解压与摘要计算在已缓冲的数据上跑，一个构造过的包可以让它跑很
// 久，请求结束之后没有理由继续跑完。
func readPackageManifest(ctx context.Context, r io.Reader) (packageManifest, error) {
	// 预算在解码器上：窗口与内存上限决定一个构造过的包能要多少内存，与它最后
	// 解出多少字节无关；解压流的字节数与条目数在下面的 tar 循环里累计。
	zr, err := zstd.NewReader(r,
		zstd.WithDecoderConcurrency(1),
		zstd.WithDecoderMaxWindow(decoderMaxWindow),
		zstd.WithDecoderMaxMemory(decoderMaxMemory),
	)
	if err != nil {
		return packageManifest{}, fmt.Errorf("%s：%w", text.Get(text.AppDecompressFailed), err)
	}
	defer zr.Close()
	tr := tar.NewReader(zr)
	entries := 0
	var unpacked int64
	digests := make(map[string]string)
	var manifest packageManifest
	found := false
	for {
		if err := ctx.Err(); err != nil {
			return packageManifest{}, err
		}
		hdr, err := tr.Next()
		if errors.Is(err, io.EOF) {
			if !found {
				return packageManifest{}, errors.New(text.Format(text.AppManifestMissing, manifestName))
			}
			if err := checkPackageFiles(manifest.Files, digests); err != nil {
				return packageManifest{}, err
			}
			return manifest, nil
		}
		if err != nil {
			return packageManifest{}, fmt.Errorf("%s：%w", text.Get(text.AppPackageReadFailed), err)
		}
		// 清单缺失时这里会把整个包扫一遍，所以工作量必须在扫描时就有上限。
		entries++
		if entries > maxPackageEntries {
			return packageManifest{}, errors.New(text.Format(text.AppPackageTooManyEntries, maxPackageEntries))
		}
		if hdr.Size > 0 {
			unpacked += hdr.Size
			if unpacked > maxUnpackedBytes {
				return packageManifest{}, errors.New(text.Format(text.AppPackageTooLarge, maxUnpackedBytes))
			}
		}
		// 启动器解包时只接受普通文件，符号链接、目录与设备节点一律拒绝。发布阶段
		// 不判这一条，收下的就是目标端必然拒绝安装的包。
		if hdr.Typeflag != tar.TypeReg {
			return packageManifest{}, errors.New(text.Format(text.AppPackageFileNotRegular, hdr.Name))
		}
		name := path.Clean(hdr.Name)
		// 只认已规范化的普通文件名：带 ./ 或 .. 的条目在解包端会落到别的路径上，
		// 清单里的名字代表不了它。
		if hdr.Name != name {
			return packageManifest{}, errors.New(text.Format(text.AppPackageFileUnexpected, hdr.Name))
		}
		if name == manifestName {
			if found {
				return packageManifest{}, errors.New(text.Format(text.AppPackageFileDuplicate, manifestName))
			}
			raw, err := io.ReadAll(io.LimitReader(tr, maxManifestBytes+1))
			if err != nil {
				return packageManifest{}, fmt.Errorf("%s：%w", text.Format(text.AppManifestReadFailed, manifestName), err)
			}
			if len(raw) > maxManifestBytes {
				return packageManifest{}, errors.New(text.Format(text.AppManifestTooLarge, manifestName, maxManifestBytes))
			}
			if err := json.Unmarshal(raw, &manifest); err != nil {
				return packageManifest{}, fmt.Errorf("%s：%w", text.Format(text.AppManifestParseFailed, manifestName), err)
			}
			found = true
			continue
		}
		// 每个成员都要算摘要：只读清单不读其余字节，证明不了归档就是清单描述的
		// 那一份，也发现不了截断。
		sum := sha256.New()
		if _, err := io.Copy(sum, tr); err != nil {
			return packageManifest{}, fmt.Errorf("%s：%w", text.Get(text.AppPackageReadFailed), err)
		}
		if _, duplicate := digests[name]; duplicate {
			return packageManifest{}, errors.New(text.Format(text.AppPackageFileDuplicate, name))
		}
		digests[name] = hex.EncodeToString(sum.Sum(nil))
	}
}

// checkPackageFiles proves that the archive and the manifest describe the same
// file set: every listed name present with the listed digest, and no member the
// manifest does not list. digests holds every non-manifest member of the archive.
// Comparing the two sets here is what makes the publish refuse a package the
// launcher would refuse to install.
func checkPackageFiles(want, got map[string]string) error {
	names := make([]string, 0, len(want)+len(got))
	for name := range want {
		names = append(names, name)
	}
	for name := range got {
		if _, listed := want[name]; !listed {
			names = append(names, name)
		}
	}
	sort.Strings(names)
	for _, name := range names {
		expected, listed := want[name]
		actual, present := got[name]
		switch {
		case !present:
			return errors.New(text.Format(text.AppPackageFileMissing, name))
		case !listed:
			return errors.New(text.Format(text.AppPackageFileUnexpected, name))
		case !strings.EqualFold(expected, actual):
			return errors.New(text.Format(text.AppPackageFileMismatch, name))
		}
	}
	return nil
}
