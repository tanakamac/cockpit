// SPDX-License-Identifier: AGPL-3.0-only

// Package server は Unix ソケットで mod からの HTTP を受ける。
//
//   - POST /events            イベントを1件受け取る（本文は Envelope の JSON）
//   - GET  /inbox?session=ID  そのセッション宛てのメッセージをロングポーリングで返す
//   - GET  /health            生存確認
package server

import (
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"log"
	"net"
	"net/http"
	"os"
	"strconv"
	"time"

	"github.com/tanakamac/cockpit/internal/event"
	"github.com/tanakamac/cockpit/internal/hub"
)

const (
	// DefaultSocket は mod 側の既定値（cockpit-bridge の socketPath）と合わせること。
	DefaultSocket = "/tmp/cockpit.sock"
	// DefaultWait と MaxWait はロングポーリングの既定と上限。mod 側の fetch のタイムアウトより短くする。
	DefaultWait = 25 * time.Second
	MaxWait     = 60 * time.Second
	// MaxBodyBytes と MaxHeaderBytes は受け取る大きさの上限。
	MaxBodyBytes   = 4 << 20
	MaxHeaderBytes = 16 << 10
	// readTimeout はリクエストを読み切るまでの猶予。
	readTimeout = 5 * time.Second
)

// SocketPath は --socket 引数、COCKPIT_SOCKET 環境変数、既定値の順に決める。
func SocketPath(args []string, env string) string {
	for i := 0; i+1 < len(args); i++ {
		if args[i] == "--socket" && args[i+1] != "" {
			return args[i+1]
		}
	}
	if env != "" {
		return env
	}
	return DefaultSocket
}

// OnEnvelope は受け取ったイベントを UI に知らせる関数。
type OnEnvelope func(event.Envelope)

type Server struct {
	path string
	srv  *http.Server
}

// Start はソケットを作って受け付けを始める。別の cockpit が動いていればエラー。
func Start(path string, h *hub.Hub, on OnEnvelope) (*Server, error) {
	if _, err := os.Lstat(path); err == nil {
		if c, err := net.Dial("unix", path); err == nil {
			c.Close()
			return nil, fmt.Errorf("%s は使用中です（cockpit がもう動いていませんか？）", path)
		}
		// 前回の残骸。
		if err := os.Remove(path); err != nil {
			return nil, err
		}
	}
	ln, err := net.Listen("unix", path)
	if err != nil {
		return nil, err
	}
	// Close でソケットのファイルを消すのは自分でやる。
	ln.(*net.UnixListener).SetUnlinkOnClose(false)
	// 自分のユーザーだけが読み書きできるようにする。
	if err := os.Chmod(path, 0o600); err != nil {
		ln.Close()
		return nil, err
	}
	srv := &http.Server{
		Handler:           Handler(h, on),
		ReadHeaderTimeout: readTimeout,
		ReadTimeout:       readTimeout,
		WriteTimeout:      MaxWait + 10*time.Second,
		MaxHeaderBytes:    MaxHeaderBytes,
		// 端末の画面を崩さないよう、接続ごとのエラーは出さない。
		ErrorLog: log.New(io.Discard, "", 0),
	}
	go srv.Serve(ln)
	return &Server{path: path, srv: srv}, nil
}

func (s *Server) Path() string { return s.path }

// Close は受け付けをやめ、ソケットを消す。
func (s *Server) Close() error {
	err := s.srv.Close()
	os.Remove(s.path)
	return err
}

func writeJSON(w http.ResponseWriter, status int, v any) {
	w.Header().Set("Content-Type", "application/json")
	w.WriteHeader(status)
	if v != nil {
		json.NewEncoder(w).Encode(v)
	}
}

func fail(w http.ResponseWriter, status int, msg string) {
	writeJSON(w, status, map[string]string{"error": msg})
}

// Handler はルーティング本体。テストからも直接呼ぶ。
func Handler(h *hub.Hub, on OnEnvelope) http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		switch r.URL.Path {
		case "/events":
			if r.Method != http.MethodPost {
				fail(w, 405, "method not allowed")
				return
			}
			body, err := io.ReadAll(http.MaxBytesReader(w, r.Body, MaxBodyBytes))
			var tooLarge *http.MaxBytesError
			if errors.As(err, &tooLarge) {
				fail(w, 413, "request too large")
				return
			} else if err != nil {
				fail(w, 400, "could not read body")
				return
			}
			env, err := event.Parse(body)
			if err != nil {
				fail(w, 400, err.Error())
				return
			}
			if on != nil {
				on(env)
			}
			h.Record(env)
			w.WriteHeader(204)
		case "/inbox":
			if r.Method != http.MethodGet {
				fail(w, 405, "method not allowed")
				return
			}
			q := r.URL.Query()
			session := q.Get("session")
			if session == "" {
				fail(w, 400, "missing `session`")
				return
			}
			wait := DefaultWait
			if ms, err := strconv.ParseUint(q.Get("wait"), 10, 64); err == nil {
				wait = time.Duration(min(ms, uint64(MaxWait/time.Millisecond))) * time.Millisecond
			}
			msgs := h.WaitOutbox(session, wait)
			if msgs == nil {
				msgs = []string{}
			}
			writeJSON(w, 200, map[string][]string{"messages": msgs})
		case "/health":
			if r.Method != http.MethodGet {
				fail(w, 405, "method not allowed")
				return
			}
			writeJSON(w, 200, map[string]bool{"ok": true})
		default:
			fail(w, 404, "not found")
		}
	})
}
