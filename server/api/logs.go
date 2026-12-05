package api

import (
	"net/http"
	"strconv"

	"mesh-server/httpx"
)

const (
	// defaultLogLines 是日志页默认取的尾部行数。
	defaultLogLines = 200
	// maxLogLines 是一次能取的最大行数：进程内缓冲只有 1024 行，取更多没有意义。
	maxLogLines = 500
)

// logsResponse 是 GET /api/admin/logs 的响应：原始日志行，从旧到新。
type logsResponse struct {
	Lines []string `json:"lines"`
}

// handleListLogs 返回最近一段日志。后端不解析也不过滤：级别与关键字过滤是
// 控制台的事，这里只负责按行数截取尾部。
func (s *Server) handleListLogs(w http.ResponseWriter, r *http.Request) {
	limit := defaultLogLines
	if raw := r.URL.Query().Get("limit"); raw != "" {
		n, err := strconv.Atoi(raw)
		if err != nil || n < 1 || n > maxLogLines {
			httpx.WriteError(w, http.StatusBadRequest, "invalid_argument")
			return
		}
		limit = n
	}
	lines := []string{}
	if s.logs != nil {
		lines = s.logs.Tail(limit)
	}
	httpx.WriteJSON(w, http.StatusOK, logsResponse{Lines: lines})
}
