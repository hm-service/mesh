package api

import (
	"io"
	"mime"
	"net/http"
	"path"
	"strings"

	"mesh-server/httpx"
)

// handleIndex serves the console entry document.
func (s *Server) handleIndex(w http.ResponseWriter, r *http.Request) {
	s.serveIndex(w, r)
}

// handleAsset serves one file of the embedded build, or the entry document for a
// console route. 静态树里没有的资源仍是 404：把换名后的资源回落到入口文档只会把
// 404 藏成一个 200 的 text/html，浏览器按 MIME 拒绝执行，表现为白屏。只有无扩展名、
// 也不在 assets/ 下的路径才当作客户端路由（/admin/device、/admin/config、
// /admin/log），交回入口文档让前端路由决定去哪一页。
func (s *Server) handleAsset(w http.ResponseWriter, r *http.Request) {
	name := path.Clean(strings.TrimPrefix(r.URL.Path, "/admin/"))
	// index.html 不是指纹文件名：缓存一年会让升级后的浏览器继续用旧入口文档去
	// 加载已经不存在的旧 asset，所以它和 /admin、/admin/ 共用无缓存的入口。
	if s.static == nil || name == "." || name == "index.html" {
		s.serveIndex(w, r)
		return
	}
	if name == ".." || strings.HasPrefix(name, "../") {
		httpx.WriteError(w, http.StatusNotFound, "not_found")
		return
	}
	file, err := s.static.Open(name)
	if err != nil {
		if isRoutePath(name) {
			s.serveIndex(w, r)
			return
		}
		httpx.WriteError(w, http.StatusNotFound, "not_found")
		return
	}
	defer func() { _ = file.Close() }()
	info, err := file.Stat()
	if err != nil || info.IsDir() {
		httpx.WriteError(w, http.StatusNotFound, "not_found")
		return
	}
	seeker, ok := file.(io.ReadSeeker)
	if !ok {
		httpx.WriteError(w, http.StatusNotFound, "not_found")
		return
	}
	w.Header().Set("Content-Type", contentTypeOf(name))
	// Vite 只给 assets/ 下的产物加内容指纹：那里的 URL 永远对应同一份字节，可以标
	// 一年不可变。public/ 的文件（favicon.svg）原样复制、名字不变，只能用 no-cache，
	// 否则换图标后浏览器最长一年不再取。
	if strings.HasPrefix(name, "assets/") {
		w.Header().Set("Cache-Control", "public, max-age=31536000, immutable")
	} else {
		w.Header().Set("Cache-Control", "no-cache")
	}
	http.ServeContent(w, r, name, info.ModTime(), seeker)
}

func (s *Server) serveIndex(w http.ResponseWriter, r *http.Request) {
	if len(s.index) == 0 {
		httpx.WriteError(w, http.StatusNotFound, "not_found")
		return
	}
	w.Header().Set("Content-Type", "text/html; charset=utf-8")
	w.Header().Set("Cache-Control", "no-store")
	w.WriteHeader(http.StatusOK)
	_, _ = w.Write(s.index)
}

// isRoutePath 判断 /admin 下的名字是不是控制台的客户端路由：没有扩展名，
// 也不在 assets/ 下。控制台的三个地址是 /admin/device、/admin/config、/admin/log。
func isRoutePath(name string) bool {
	return !strings.HasPrefix(name, "assets/") && path.Ext(name) == ""
}

func contentTypeOf(name string) string {
	if ct := mime.TypeByExtension(path.Ext(name)); ct != "" {
		return ct
	}
	return "application/octet-stream"
}
