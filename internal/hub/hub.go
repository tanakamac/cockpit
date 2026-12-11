// SPDX-License-Identifier: AGPL-3.0-only

// Package hub はセッションごとの状態と、TUI から各セッションへ送るメッセージの受け箱。
// サーバーと UI のゴルーチンが共有する。
package hub

import (
	"sync"
	"time"

	"github.com/tanakamac/cockpit/internal/event"
)

// MaxEventsPerSession は1セッションが覚えておくイベント数の上限。
const MaxEventsPerSession = 10_000

// Stamped は受け取った時刻（UNIX エポックからのミリ秒）付きのイベント。
type Stamped struct {
	AtMs  uint64
	Event event.Event
}

// NowMs は現在時刻（UNIX エポックからのミリ秒）。
func NowMs() uint64 { return uint64(time.Now().UnixMilli()) }

type session struct {
	id, cwd string
	events  []Stamped
	ended   bool
	outbox  []string
	// 受け箱に何か入ったら閉じて、待っている人を起こす。
	wake chan struct{}
}

// Summary はセッションの要約。
type Summary struct {
	ID, Cwd    string
	EventCount int
	Ended      bool
}

// Hub はゼロ値では使えない。New で作る。
type Hub struct {
	mu       sync.Mutex
	sessions []*session
}

func New() *Hub { return &Hub{} }

func (h *Hub) session(id string) *session {
	for _, s := range h.sessions {
		if s.id == id {
			return s
		}
	}
	s := &session{id: id, wake: make(chan struct{})}
	h.sessions = append(h.sessions, s)
	return s
}

func (h *Hub) Record(env event.Envelope) { h.RecordAt(env, NowMs()) }

func (h *Hub) RecordAt(env event.Envelope, atMs uint64) {
	h.mu.Lock()
	defer h.mu.Unlock()
	s := h.session(env.SessionID)
	if env.Cwd != "" {
		s.cwd = env.Cwd
	}
	switch env.Event.(type) {
	case event.SessionStart:
		s.ended = false
	case event.SessionEnd:
		s.ended = true
	}
	if len(s.events) >= MaxEventsPerSession {
		s.events = append(s.events[:0:0], s.events[1:]...)
	}
	s.events = append(s.events, Stamped{AtMs: atMs, Event: env.Event})
}

// Send は既知のセッションに送る。知らないセッションなら false。
func (h *Hub) Send(id, text string) bool {
	h.mu.Lock()
	defer h.mu.Unlock()
	for _, s := range h.sessions {
		if s.id == id {
			s.outbox = append(s.outbox, text)
			close(s.wake)
			s.wake = make(chan struct{})
			return true
		}
	}
	return false
}

// WaitOutbox は受け箱にメッセージが入るか timeout が過ぎるまで待ち、溜まった分を全部取り出す。
// mod のロングポーリングから呼ばれる。初めて見るセッションはここで登録する。
func (h *Hub) WaitOutbox(id string, timeout time.Duration) []string {
	deadline := time.NewTimer(timeout)
	defer deadline.Stop()
	for {
		h.mu.Lock()
		s := h.session(id)
		if len(s.outbox) > 0 {
			out := s.outbox
			s.outbox = nil
			h.mu.Unlock()
			return out
		}
		wake := s.wake
		h.mu.Unlock()
		select {
		case <-wake:
		case <-deadline.C:
			return nil
		}
	}
}

func (h *Hub) Sessions() []Summary {
	h.mu.Lock()
	defer h.mu.Unlock()
	out := make([]Summary, len(h.sessions))
	for i, s := range h.sessions {
		out[i] = Summary{ID: s.id, Cwd: s.cwd, EventCount: len(s.events), Ended: s.ended}
	}
	return out
}

func (h *Hub) Events(id string) []Stamped {
	h.mu.Lock()
	defer h.mu.Unlock()
	for _, s := range h.sessions {
		if s.id == id {
			return append([]Stamped(nil), s.events...)
		}
	}
	return nil
}
