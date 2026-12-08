package publish

import (
	"context"
	"errors"
	"net/http"
	"net/http/httptest"
	"strconv"
	"testing"
	"time"

	"mesh-server/text"
)

// TestOpenDownloadRejectsADeclaredOversizeBody pins the declared-size check: a
// response that announces more than maxReleaseBytes is refused before the body
// is read, so an oversized publish never pays for the transfer. The handler
// writes nothing, so a reader would block until the client timeout.
func TestOpenDownloadRejectsADeclaredOversizeBody(t *testing.T) {
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Length", strconv.Itoa(maxReleaseBytes+1))
		w.WriteHeader(http.StatusOK)
	}))
	defer srv.Close()

	client := &http.Client{Timeout: 2 * time.Second}
	body, _, err := openDownload(context.Background(), client, srv.URL)
	if err == nil {
		if body != nil {
			_ = body.Close()
		}
		t.Fatal("a body larger than maxReleaseBytes was accepted")
	}

	if err.Error() != text.Get(text.AppFileTooLarge) {
		t.Fatalf("error = %q, want the size message", err)
	}
}

// TestOpenDownloadAcceptsAnUnstatedLength keeps the fallback: a chunked response
// has no Content-Length, and the read-time bound is what protects it.
func TestOpenDownloadAcceptsAnUnstatedLength(t *testing.T) {
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		w.WriteHeader(http.StatusOK)
		_, _ = w.Write([]byte("hello"))
		if f, ok := w.(http.Flusher); ok {
			f.Flush()
		}
	}))
	defer srv.Close()

	client := &http.Client{Timeout: 2 * time.Second}
	body, length, err := openDownload(context.Background(), client, srv.URL)
	if err != nil {
		t.Fatalf("open: %v", err)
	}
	defer func() { _ = body.Close() }()
	if length != -1 {
		t.Fatalf("content length = %d, want -1 for a streamed body", length)
	}
}

// TestReserveBoundsTheVerifications pins the resource bound of one verification:
// 额度只有一份，第二个请求当场拿到 ErrBusy 而不是排队等内存；释放之后可以再占。
func TestReserveBoundsTheVerifications(t *testing.T) {
	v := New(&http.Client{}, nil)
	release, err := v.Reserve()
	if err != nil {
		t.Fatalf("Reserve() error: %v", err)
	}
	if _, err := v.Reserve(); !errors.Is(err, ErrBusy) {
		t.Fatalf("Reserve() while the budget is taken = %v, want ErrBusy", err)
	}
	release()
	second, err := v.Reserve()
	if err != nil {
		t.Fatalf("Reserve() after the release: %v", err)
	}
	second()
}
