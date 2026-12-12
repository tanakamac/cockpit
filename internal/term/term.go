// SPDX-License-Identifier: AGPL-3.0-only

// Package term は端末の制御。外部モジュールを使わず、raw モードの切り替えと画面サイズの取得は
// stty に任せる（macOS / Linux 前提）。
package term

import (
	"errors"
	"os"
	"os/exec"
	"strconv"
	"strings"
	"unicode/utf8"

	"github.com/tanakamac/cockpit/internal/app"
)

func stty(args ...string) (string, error) {
	cmd := exec.Command("stty", args...)
	cmd.Stdin = os.Stdin
	out, err := cmd.Output()
	if err != nil {
		return "", errors.New("stty failed")
	}
	return string(out), nil
}

// Size は（列数, 行数）。取れなければ 80×24。
func Size() (int, int) {
	if out, err := stty("size"); err == nil {
		if f := strings.Fields(out); len(f) == 2 {
			rows, e1 := strconv.Atoi(f[0])
			cols, e2 := strconv.Atoi(f[1])
			if e1 == nil && e2 == nil && cols > 0 && rows > 0 {
				return cols, rows
			}
		}
	}
	return 80, 24
}

// Screen は raw モードと代替画面。Restore で元に戻す。
type Screen struct{ saved string }

// Enter は raw モードと代替画面に入る。
func Enter() (*Screen, error) {
	saved, err := stty("-g")
	if err != nil {
		return nil, err
	}
	if _, err := stty("raw", "-echo"); err != nil {
		return nil, err
	}
	// 代替画面、カーソル非表示、画面消去。
	os.Stdout.WriteString("\x1b[?1049h\x1b[?25l\x1b[2J")
	return &Screen{saved: strings.TrimSpace(saved)}, nil
}

func (s *Screen) Restore() {
	os.Stdout.WriteString("\x1b[0m\x1b[?25h\x1b[?1049l")
	stty(s.saved)
}

// ParseKeys は端末から届いたバイト列をキーに分ける。途中で切れたマルチバイトや ESC 列は、
// 返り値の2つ目（使い切ったバイト数）を見て次回に回す。
func ParseKeys(buf []byte) ([]app.Key, int) {
	var keys []app.Key
	push := func(k app.KeyKind) { keys = append(keys, app.Key{Kind: k}) }
	i := 0
loop:
	for i < len(buf) {
		switch b := buf[i]; {
		case b == 0x1b:
			switch {
			case i+1 >= len(buf):
				// ESC だけで止まっている：単独の Esc とみなす（矢印キーは1回の read でまとめて届く）。
				push(app.KeyEsc)
				i++
			case buf[i+1] == '[' || buf[i+1] == 'O':
				if i+2 >= len(buf) {
					break loop
				}
				code := buf[i+2]
				// CSI の終端まで読む（例: ESC [ 1 ; 5 C）。
				j := i + 2
				for j < len(buf) && !(buf[j] >= 0x40 && buf[j] <= 0x7e) {
					j++
				}
				if j >= len(buf) {
					break loop
				}
				fin := code
				if code >= '0' && code <= '9' {
					fin = buf[j]
				}
				switch fin {
				case 'A':
					push(app.KeyUp)
				case 'B':
					push(app.KeyDown)
				case 'C':
					push(app.KeyRight)
				case 'D':
					push(app.KeyLeft)
				}
				i = j + 1
			default:
				push(app.KeyEsc)
				i++
			}
		case b == '\r' || b == '\n':
			push(app.KeyEnter)
			i++
		case b == 0x7f || b == 0x08:
			push(app.KeyBackspace)
			i++
		case b == 0x03:
			push(app.KeyCtrlC)
			i++
		case b == '\t':
			push(app.KeyTab)
			i++
		case b < 0x20:
			i++
		default:
			var n int
			switch {
			case b <= 0x7f:
				n = 1
			case b >= 0xc0 && b <= 0xdf:
				n = 2
			case b >= 0xe0 && b <= 0xef:
				n = 3
			case b >= 0xf0 && b <= 0xf7:
				n = 4
			default:
				i++
				continue
			}
			if i+n > len(buf) {
				break loop
			}
			if utf8.Valid(buf[i : i+n]) {
				for _, r := range string(buf[i : i+n]) {
					keys = append(keys, app.Char(r))
				}
			}
			i += n
		}
	}
	return keys, i
}
