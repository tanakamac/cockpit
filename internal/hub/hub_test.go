// SPDX-License-Identifier: AGPL-3.0-only

package hub

import (
	"slices"
	"testing"
	"time"

	"github.com/tanakamac/cockpit/internal/event"
)

func env(id string, e event.Event) event.Envelope {
	return event.Envelope{SessionID: id, Cwd: "/w", Event: e}
}

func TestRecordsEventsPerSessionInFirstSeenOrder(t *testing.T) {
	h := New()
	h.Record(env("b", event.SessionStart{Interactive: true}))
	h.Record(env("a", event.SessionStart{Interactive: true}))
	h.Record(env("b", event.SessionEnd{}))
	s := h.Sessions()
	if len(s) != 2 || s[0].ID != "b" || s[1].ID != "a" {
		t.Fatalf("order: %+v", s)
	}
	if s[0].EventCount != 2 || !s[0].Ended || s[1].EventCount != 1 || s[1].Ended {
		t.Errorf("counts: %+v", s)
	}
}

func TestKeepsAtMostTheLimit(t *testing.T) {
	h := New()
	for i := range MaxEventsPerSession + 5 {
		h.RecordAt(env("s", event.SessionEnd{}), uint64(i))
	}
	ev := h.Events("s")
	if len(ev) != MaxEventsPerSession || ev[0].AtMs != 5 {
		t.Errorf("len=%d first=%d", len(ev), ev[0].AtMs)
	}
}

func TestSendToUnknownSessionFails(t *testing.T) {
	if New().Send("nobody", "hi") {
		t.Error("sent")
	}
}

func TestWaitReturnsQueuedMessagesImmediately(t *testing.T) {
	h := New()
	h.Record(env("s", event.SessionStart{}))
	h.Send("s", "one")
	h.Send("s", "two")
	if got := h.WaitOutbox("s", 5*time.Second); !slices.Equal(got, []string{"one", "two"}) {
		t.Errorf("got %v", got)
	}
	if got := h.WaitOutbox("s", 10*time.Millisecond); len(got) != 0 {
		t.Errorf("got %v", got)
	}
}

func TestWaitWakesWhenAMessageArrives(t *testing.T) {
	h := New()
	h.Record(env("s", event.SessionStart{}))
	done := make(chan []string)
	start := time.Now()
	go func() { done <- h.WaitOutbox("s", 10*time.Second) }()
	time.Sleep(50 * time.Millisecond)
	h.Send("s", "hello")
	if got := <-done; !slices.Equal(got, []string{"hello"}) {
		t.Errorf("got %v", got)
	}
	if time.Since(start) > 5*time.Second {
		t.Error("too slow")
	}
}

func TestWaitTimesOutAndRegistersTheSession(t *testing.T) {
	h := New()
	start := time.Now()
	if got := h.WaitOutbox("new", 30*time.Millisecond); len(got) != 0 {
		t.Errorf("got %v", got)
	}
	if time.Since(start) < 30*time.Millisecond {
		t.Error("returned early")
	}
	if !h.Send("new", "now known") {
		t.Error("not registered")
	}
}
