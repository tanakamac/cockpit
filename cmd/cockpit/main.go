// SPDX-License-Identifier: AGPL-3.0-only

// cockpit の入口。
//
//   - cockpit：実行中のセッションを待ち受けて描く（LIVE）。Tab で定義の表示（SIM）に切り替え
//   - cockpit sim：定義の表示（SIM）から始める
//   - cockpit --headless：画面を使わない。届いたイベントを1行ずつ出し、標準入力の各行を
//     直近に動いたセッションへ送る（スクリプトやテスト用）
//   - cockpit preview <出力先>：見本の画面を SVG に書き出す（PR やドキュメント用）。
//     --claude <フォルダ> を付けると、そのフォルダの定義を SIM で描いて書き出す
//   - cockpit version：版を出す
//
// 共通のオプション：--socket <パス>、--claude <.claude フォルダ>（何度でも。省略時は
// 作業フォルダの .claude と ~/.claude）
package main

import (
	"bufio"
	"errors"
	"fmt"
	"os"
	"os/signal"
	"path/filepath"
	"regexp"
	"runtime/debug"
	"slices"
	"strings"
	"syscall"
	"time"

	"github.com/tanakamac/cockpit/internal/app"
	"github.com/tanakamac/cockpit/internal/defs"
	"github.com/tanakamac/cockpit/internal/event"
	"github.com/tanakamac/cockpit/internal/fixtures"
	"github.com/tanakamac/cockpit/internal/graph"
	"github.com/tanakamac/cockpit/internal/hub"
	"github.com/tanakamac/cockpit/internal/live"
	"github.com/tanakamac/cockpit/internal/render"
	"github.com/tanakamac/cockpit/internal/server"
	"github.com/tanakamac/cockpit/internal/term"
)

// version はリリースのビルドで -ldflags "-X main.version=v1.2.3" として埋め込む。
// go install で入れたときはモジュールの版を使う。
var version = ""

// reloadEvery は定義を読み直す間隔。保存した変更がこの間隔で画面に出る。
const reloadEvery = 2 * time.Second

func versionString() string {
	if version != "" {
		return version
	}
	if info, ok := debug.ReadBuildInfo(); ok && info.Main.Version != "" && info.Main.Version != "(devel)" {
		return info.Main.Version
	}
	return "dev"
}

func home() string {
	if h := os.Getenv("HOME"); filepath.IsAbs(h) {
		return h
	}
	return ""
}

// roots は --claude で渡された根。なければ既定（作業フォルダと ~/.claude）。
func roots(args []string) []string {
	var given []string
	for i := 0; i+1 < len(args); i++ {
		if args[i] == "--claude" {
			given = append(given, args[i+1])
		}
	}
	if len(given) > 0 {
		return given
	}
	cwd, err := os.Getwd()
	if err != nil {
		cwd = "."
	}
	return defs.DefaultRoots(cwd, home())
}

func loadDefinitions(roots []string) []*graph.Graph {
	d := defs.Load(roots)
	return graph.Definitions(&d, home())
}

func main() {
	args := os.Args
	sub := ""
	if len(args) > 1 {
		sub = args[1]
	}
	socket := server.SocketPath(args, os.Getenv("COCKPIT_SOCKET"))
	var err error
	switch {
	case sub == "version" || sub == "--version":
		fmt.Println("cockpit", versionString())
	case sub == "preview":
		dir := "preview"
		if len(args) > 2 && !strings.HasPrefix(args[2], "--") {
			dir = args[2]
		}
		var defRoots []string
		if slices.Contains(args, "--claude") {
			defRoots = roots(args)
		}
		err = preview(dir, defRoots)
	case sub == "sim":
		err = run(args, socket, app.Sim)
	case slices.Contains(args, "--headless"):
		err = headless(socket)
	default:
		err = run(args, socket, app.Live)
	}
	if err != nil {
		fmt.Fprintln(os.Stderr, "cockpit:", err)
		os.Exit(1)
	}
}

func writeSVG(dir, name string, a *app.App, now uint64, w, h int) error {
	path := filepath.Join(dir, name)
	if err := os.WriteFile(path, []byte(render.Render(a, now, w, h).ToSVG()), 0o644); err != nil {
		return err
	}
	fmt.Println(path)
	return nil
}

var unsafeName = regexp.MustCompile(`[^A-Za-z0-9-]`)

func preview(dir string, claude []string) error {
	if err := os.MkdirAll(dir, 0o755); err != nil {
		return err
	}
	if claude != nil {
		// 実際の定義を SIM で、レーンごとに1枚ずつ。
		lanes := loadDefinitions(claude)
		if len(lanes) == 0 {
			return errors.New("定義が見つかりません")
		}
		a := app.New("")
		a.View = app.Sim
		a.SetDefinitions(lanes)
		if err := writeSVG(dir, "sim-overview.svg", a, 0, 160, 56); err != nil {
			return err
		}
		for i := range lanes {
			name := fmt.Sprintf("sim-%02d-%s.svg", i+1, unsafeName.ReplaceAllString(a.ActiveGraph().ID, "_"))
			if err := writeSVG(dir, name, a, 0, 160, 56); err != nil {
				return err
			}
			a.Handle(app.Key{Kind: app.KeyRight})
		}
		return nil
	}
	shots := []struct {
		name string
		mk   func() (*app.App, uint64)
		w, h int
	}{
		{"sessions.svg", fixtures.SampleApp, 140, 52},
		{"typing.svg", fixtures.SampleAppTyping, 140, 52},
		{"loop.svg", fixtures.SampleLoopApp, 120, 52},
		{"sim.svg", fixtures.SampleSimApp, 140, 60},
		{"empty.svg", func() (*app.App, uint64) { return app.New("/tmp/cockpit.sock"), 0 }, 100, 24},
	}
	for _, s := range shots {
		a, now := s.mk()
		if err := writeSVG(dir, s.name, a, now, s.w, s.h); err != nil {
			return err
		}
	}
	return nil
}

// onSignal は終了のシグナルで後始末をしてから終わる。
func onSignal(cleanup func()) {
	ch := make(chan os.Signal, 1)
	signal.Notify(ch, os.Interrupt, syscall.SIGTERM, syscall.SIGHUP)
	go func() {
		<-ch
		cleanup()
		os.Exit(130)
	}()
}

func headless(path string) error {
	h := hub.New()
	srv, err := server.Start(path, h, func(e event.Envelope) {
		fmt.Printf("[%s] %s\n", event.Short(e.SessionID), e.Event.Describe())
	})
	if err != nil {
		return err
	}
	defer srv.Close()
	onSignal(func() { srv.Close() })
	fmt.Printf("cockpit: %s で待ち受け中\n", srv.Path())
	in := bufio.NewScanner(os.Stdin)
	for in.Scan() {
		text := strings.TrimSpace(in.Text())
		if text == "" {
			continue
		}
		sessions := h.Sessions()
		if len(sessions) > 0 && h.Send(sessions[len(sessions)-1].ID, text) {
			fmt.Printf("→ %s へ送信\n", event.Short(sessions[len(sessions)-1].ID))
		} else {
			fmt.Println("送信先のセッションがありません")
		}
	}
	return in.Err()
}

func run(args []string, socket string, view app.View) (err error) {
	defRoots := roots(args)
	h := hub.New()
	changed := make(chan struct{}, 1)
	srv, serr := server.Start(socket, h, func(event.Envelope) {
		select {
		case changed <- struct{}{}:
		default:
		}
	})
	switch {
	case serr == nil:
		defer srv.Close()
	case view == app.Sim:
		// SIM から始めるときは、ソケットが使えなくても（別の cockpit が動いていても）定義は見られる。
		fmt.Fprintf(os.Stderr, "cockpit: LIVE は使えません（%v）\n", serr)
	default:
		return serr
	}

	// キー入力は別のゴルーチンで読み、メインのループに渡す。
	input := make(chan []byte)
	go func() {
		buf := make([]byte, 256)
		for {
			n, err := os.Stdin.Read(buf)
			if n > 0 {
				input <- slices.Clone(buf[:n])
			}
			if err != nil {
				close(input)
				return
			}
		}
	}()

	screen, err := term.Enter()
	if err != nil {
		return err
	}
	restore := func() {
		screen.Restore()
		if srv != nil {
			srv.Close()
		}
	}
	defer screen.Restore()
	// パニックしても端末を元に戻す。
	defer func() {
		if p := recover(); p != nil {
			restore()
			panic(p)
		}
	}()
	onSignal(restore)

	label := "（使えません）"
	if srv != nil {
		label = srv.Path()
	}
	a := app.New(label)
	a.View = view
	var pending []byte
	var lastW, lastH int
	var lastReload time.Time
	tick := time.NewTicker(500 * time.Millisecond)
	defer tick.Stop()
	for {
		if time.Since(lastReload) >= reloadEvery {
			a.SetDefinitions(loadDefinitions(defRoots))
			lastReload = time.Now()
		}
		var graphs []*graph.Graph
		for _, s := range h.Sessions() {
			graphs = append(graphs, live.Build(s.ID, s.Cwd, h.Events(s.ID)))
		}
		a.SetGraphs(graphs)
		w, hh := term.Size()
		var out strings.Builder
		if w != lastW || hh != lastH {
			out.WriteString("\x1b[2J")
			lastW, lastH = w, hh
		}
		out.WriteString(render.Render(a, hub.NowMs(), w, hh).ToANSI())
		if _, err := os.Stdout.WriteString(out.String()); err != nil {
			return err
		}

		// 実行中の経過時間のため、何もなくても0.5秒ごとに描き直す。
		select {
		case b, ok := <-input:
			if !ok {
				return nil
			}
			pending = append(pending, b...)
			keys, used := term.ParseKeys(pending)
			pending = pending[used:]
			for _, k := range keys {
				switch act := a.Handle(k); act.Kind {
				case app.Quit:
					return nil
				case app.Send:
					if !h.Send(act.Session, act.Text) {
						a.Notice = "送信できませんでした（セッションが見つかりません）"
					}
				}
			}
		case <-changed:
		case <-tick.C:
		}
	}
}
