// SPDX-License-Identifier: AGPL-3.0-only

package server

import (
	"context"
	"io"
	"net"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/tanakamac/cockpit/internal/event"
	"github.com/tanakamac/cockpit/internal/hub"
)

func do(h http.Handler, method, target, body string) (int, string) {
	rec := httptest.NewRecorder()
	h.ServeHTTP(rec, httptest.NewRequest(method, target, strings.NewReader(body)))
	return rec.Code, strings.TrimSpace(rec.Body.String())
}

func TestRoutesEventsAndInbox(t *testing.T) {
	hb := hub.New()
	var got []event.Envelope
	h := Handler(hb, func(e event.Envelope) { got = append(got, e) })
	ev := `{"session":{"id":"s","cwd":"/w"},"event":{"kind":"session.start","interactive":true}}`
	if code, _ := do(h, "POST", "/events", ev); code != 204 || len(got) != 1 {
		t.Fatalf("code=%d got=%v", code, got)
	}
	hb.Send("s", "hi")
	if code, body := do(h, "GET", "/inbox?session=s&wait=10", ""); code != 200 || body != `{"messages":["hi"]}` {
		t.Errorf("%d %s", code, body)
	}
	if code, body := do(h, "GET", "/inbox?session=s&wait=10", ""); code != 200 || body != `{"messages":[]}` {
		t.Errorf("%d %s", code, body)
	}
	if code, body := do(h, "GET", "/health", ""); code != 200 || body != `{"ok":true}` {
		t.Errorf("%d %s", code, body)
	}
}

func TestRejectsBadInput(t *testing.T) {
	h := Handler(hub.New(), nil)
	for _, c := range []struct {
		method, target, body string
		want                 int
	}{
		{"POST", "/events", "{", 400},
		{"POST", "/events", `{"session":{"id":"s"},"event":{"kind":"?"}}`, 400},
		{"POST", "/events", strings.Repeat(" ", MaxBodyBytes+1), 413},
		{"GET", "/inbox", "", 400},
		{"GET", "/events", "", 405},
		{"POST", "/inbox?session=s", "", 405},
		{"GET", "/nope", "", 404},
	} {
		if code, _ := do(h, c.method, c.target, c.body); code != c.want {
			t.Errorf("%s %s: %d want %d", c.method, c.target, code, c.want)
		}
	}
}

func TestPicksTheSocketPath(t *testing.T) {
	if SocketPath([]string{"cockpit", "--socket", "/x.sock"}, "/env.sock") != "/x.sock" ||
		SocketPath([]string{"cockpit"}, "/env.sock") != "/env.sock" ||
		SocketPath([]string{"cockpit"}, "") != DefaultSocket {
		t.Error("SocketPath")
	}
}

func TestServesOverAUnixSocket(t *testing.T) {
	path := filepath.Join(t.TempDir(), "c.sock")
	hb := hub.New()
	s, err := Start(path, hb, nil)
	if err != nil {
		t.Fatal(err)
	}
	info, err := os.Stat(path)
	if err != nil || info.Mode().Perm() != 0o600 {
		t.Fatalf("mode %v %v", info.Mode(), err)
	}
	if _, err := Start(path, hb, nil); err == nil {
		t.Error("second server started on the same socket")
	}
	client := http.Client{Transport: &http.Transport{DialContext: func(ctx context.Context, _, _ string) (net.Conn, error) {
		return (&net.Dialer{}).DialContext(ctx, "unix", path)
	}}}
	res, err := client.Post("http://cockpit/events", "application/json",
		strings.NewReader(`{"session":{"id":"s"},"event":{"kind":"session.end"}}`))
	if err != nil || res.StatusCode != 204 {
		t.Fatalf("%v %v", res, err)
	}
	res.Body.Close()
	if len(hb.Events("s")) != 1 {
		t.Error("not recorded")
	}
	// 大きすぎるヘッダーは断る。
	res, err = client.Get("http://cockpit/health?x=" + strings.Repeat("a", 2*MaxHeaderBytes))
	if err == nil {
		io.Copy(io.Discard, res.Body)
		res.Body.Close()
		if res.StatusCode != 431 {
			t.Errorf("huge header: %d", res.StatusCode)
		}
	}
	s.Close()
	if _, err := os.Stat(path); !os.IsNotExist(err) {
		t.Error("socket file left behind")
	}
	// 残骸があっても起動できる。
	os.WriteFile(path, nil, 0o600)
	s, err = Start(path, hb, nil)
	if err != nil {
		t.Fatal(err)
	}
	s.Close()
}
