// SPDX-License-Identifier: AGPL-3.0-only

// Package event は正規化したイベント型。どの入力（いまは cockpit-bridge mod）から来ても、
// この1つの型にそろえる。
package event

import (
	"encoding/json"
	"errors"
	"fmt"
	"math"
	"unicode/utf8"
)

// Event は次のいずれか：SessionStart, SessionEnd, AgentSpawn, ToolCall, ToolDone, TurnComplete。
// 外のパッケージから種類を足せないよう、閉じたインターフェースにしている。
type Event interface {
	// Describe は1行の説明文。行表示とテストで使う。
	Describe() string
	sealed()
}

type SessionStart struct{ Interactive bool }

type SessionEnd struct{}

// AgentSpawn はサブエージェントの起動。Parent が空ならメインループから。
type AgentSpawn struct {
	Agent, Parent, AgentType, Description, Model string
}

type ToolCall struct{ Agent, Tool, CallID string }

type ToolDone struct {
	Agent, Tool, CallID string
	OK                  bool
}

// TurnComplete はターンの終了。Agent が空ならメインループ。
type TurnComplete struct {
	Agent, Reason string
	DurationMs    uint64
}

func (SessionStart) sealed() {}
func (SessionEnd) sealed()   {}
func (AgentSpawn) sealed()   {}
func (ToolCall) sealed()     {}
func (ToolDone) sealed()     {}
func (TurnComplete) sealed() {}

// Envelope は mod から届く電文：どのセッションで何が起きたか。
type Envelope struct {
	SessionID string
	Cwd       string
	Event     Event
}

// wire は電文の JSON の形。値が来なかったことと空文字を区別しなくてよいので、そのまま受ける。
type wire struct {
	Session *struct {
		ID  string `json:"id"`
		Cwd string `json:"cwd"`
	} `json:"session"`
	Event *struct {
		Kind        string   `json:"kind"`
		Interactive bool     `json:"interactive"`
		AgentID     string   `json:"agentId"`
		ParentID    string   `json:"parentId"`
		AgentType   string   `json:"agentType"`
		Description string   `json:"description"`
		Model       string   `json:"model"`
		Tool        string   `json:"tool"`
		CallID      string   `json:"callId"`
		OK          *bool    `json:"ok"`
		Reason      string   `json:"reason"`
		DurationMs  *float64 `json:"durationMs"`
	} `json:"event"`
}

func required(name, v string) error {
	if v == "" {
		return fmt.Errorf("missing string field `%s`", name)
	}
	return nil
}

// MaxDepth は電文の JSON の入れ子の上限。電文は浅いので、深いものは読まずに断る。
const MaxDepth = 256

// tooDeep は文字列の外の括弧を数えて、入れ子が MaxDepth を超えるかを見る。
func tooDeep(data []byte) bool {
	depth, inString, escaped := 0, false, false
	for _, b := range data {
		switch {
		case inString:
			switch {
			case escaped:
				escaped = false
			case b == '\\':
				escaped = true
			case b == '"':
				inString = false
			}
		case b == '"':
			inString = true
		case b == '{' || b == '[':
			if depth++; depth > MaxDepth {
				return true
			}
		case b == '}' || b == ']':
			depth--
		}
	}
	return false
}

// Parse は電文の JSON を読む。
func Parse(data []byte) (Envelope, error) {
	if tooDeep(data) {
		return Envelope{}, fmt.Errorf("入れ子が %d 段を超えています", MaxDepth)
	}
	var w wire
	if err := json.Unmarshal(data, &w); err != nil {
		return Envelope{}, err
	}
	if w.Session == nil {
		return Envelope{}, errors.New("missing `session`")
	}
	if w.Event == nil {
		return Envelope{}, errors.New("missing `event`")
	}
	e := w.Event
	if err := required("kind", e.Kind); err != nil {
		return Envelope{}, err
	}
	var ev Event
	switch e.Kind {
	case "session.start":
		ev = SessionStart{Interactive: e.Interactive}
	case "session.end":
		ev = SessionEnd{}
	case "agent.spawn":
		if err := required("agentType", e.AgentType); err != nil {
			return Envelope{}, err
		}
		ev = AgentSpawn{Agent: e.AgentID, Parent: e.ParentID, AgentType: e.AgentType, Description: e.Description, Model: e.Model}
	case "tool.call", "tool.done":
		if err := required("tool", e.Tool); err != nil {
			return Envelope{}, err
		}
		if err := required("callId", e.CallID); err != nil {
			return Envelope{}, err
		}
		if e.Kind == "tool.call" {
			ev = ToolCall{Agent: e.AgentID, Tool: e.Tool, CallID: e.CallID}
		} else {
			if e.OK == nil {
				return Envelope{}, errors.New("missing bool field `ok`")
			}
			ev = ToolDone{Agent: e.AgentID, Tool: e.Tool, CallID: e.CallID, OK: *e.OK}
		}
	case "turn.complete":
		if err := required("reason", e.Reason); err != nil {
			return Envelope{}, err
		}
		var ms uint64
		if e.DurationMs != nil && *e.DurationMs > 0 {
			ms = uint64(math.Min(*e.DurationMs, math.MaxInt64))
		}
		ev = TurnComplete{Agent: e.AgentID, Reason: e.Reason, DurationMs: ms}
	default:
		return Envelope{}, fmt.Errorf("unknown event kind `%s`", e.Kind)
	}
	if err := required("id", w.Session.ID); err != nil {
		return Envelope{}, err
	}
	return Envelope{SessionID: w.Session.ID, Cwd: w.Session.Cwd, Event: ev}, nil
}

// Short は ID を先頭8文字に縮める（文字の境界で切る）。
func Short(id string) string {
	if utf8.RuneCountInString(id) <= 8 {
		return id
	}
	return string([]rune(id)[:8])
}

func who(agent string) string {
	if agent == "" {
		return "main"
	}
	return "agent:" + Short(agent)
}

func (e SessionStart) Describe() string {
	if e.Interactive {
		return "セッション開始"
	}
	return "セッション開始（非対話）"
}

func (SessionEnd) Describe() string { return "セッション終了" }

func (e AgentSpawn) Describe() string {
	s := who(e.Parent) + " → サブエージェント起動 " + e.AgentType
	if e.Model != "" {
		s += " (" + e.Model + ")"
	}
	s += " "
	if e.Agent != "" {
		s += "[" + Short(e.Agent) + "]"
	}
	if e.Description != "" {
		s += " 「" + e.Description + "」"
	}
	return s
}

func (e ToolCall) Describe() string { return who(e.Agent) + " ◐ " + e.Tool }

func (e ToolDone) Describe() string {
	mark := "✕"
	if e.OK {
		mark = "✓"
	}
	return who(e.Agent) + " " + mark + " " + e.Tool
}

func (e TurnComplete) Describe() string {
	return fmt.Sprintf("%s ターン終了 (%s, %.1fs)", who(e.Agent), e.Reason, float64(e.DurationMs)/1000)
}
