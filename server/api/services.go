package api

import (
	"errors"
	"net/http"

	"mesh-server/app"
	"mesh-server/httpx"
	"mesh-server/text"
)

// servicesResponse 是管理面的服务清单：hash 与整份清单（contract/admin-api.md
// 「服务清单」）。客户端心跳里收到的 update.services 与它同构。
type servicesResponse struct {
	Hash   string             `json:"hash"`
	Groups []app.ServiceGroup `json:"groups"`
}

// saveServicesRequest 是 PUT /api/admin/services：整体替换，没有字段级合并。
// 用指针区分「groups 缺席」与「空数组」：前者是坏请求，后者是清空清单。
type saveServicesRequest struct {
	Groups *[]app.ServiceGroup `json:"groups"`
}

func (s *Server) handleServices(w http.ResponseWriter, r *http.Request) {
	s.writeServices(w)
}

// writeServices answers with the list as it is stored. GET and PUT share it: the
// response always describes the state the next heartbeat will deliver.
func (s *Server) writeServices(w http.ResponseWriter) {
	snapshot := s.app.Services()
	httpx.WriteJSON(w, http.StatusOK, servicesResponse{Hash: snapshot.Hash, Groups: snapshot.Groups})
}

// handleSaveServices validates and replaces the whole list. 任何一项不合法都整体
// 拒绝：清单是一个整体，保存半份会让管理面看到的与客户端探测的对不上。
func (s *Server) handleSaveServices(w http.ResponseWriter, r *http.Request) {
	var req saveServicesRequest
	if !httpx.DecodeJSON(w, r, &req) {
		return
	}
	if req.Groups == nil {
		httpx.WriteErrorDetail(w, http.StatusBadRequest, "invalid_request", text.Get(text.APIServicesRequired))
		return
	}
	if _, err := s.app.SetServices(*req.Groups); err != nil {
		if invalid, ok := errors.AsType[*app.ValidationError](err); ok {
			httpx.WriteErrorDetail(w, http.StatusBadRequest, "invalid_service", invalid.Message)
			return
		}
		s.logger.Error("save services", "error", err)
		httpx.WriteError(w, http.StatusInternalServerError, "internal")
		return
	}
	s.writeServices(w)
}
