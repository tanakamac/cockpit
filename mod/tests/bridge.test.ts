// SPDX-License-Identifier: AGPL-3.0-only

// cockpit-bridge のテスト。Node 標準の node:test だけで動かす（外部依存なし）。
// 後半は本物の cockpit を起動し、mod の役を Node の http で演じて通しで確かめる。
//
//   go build -o bin/cockpit ./cmd/cockpit && node --test mod/tests/
//
// 別の場所のバイナリを使うときは COCKPIT_BIN で指定する。CI では、バイナリがなければ飛ばさずに落とす。

import { test } from "node:test";
import assert from "node:assert/strict";
import http from "node:http";
import { spawn } from "node:child_process";
import { existsSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, dirname } from "node:path";
import { fileURLToPath } from "node:url";
import { envelope, inboxUrl, parseInbox, register, RETRY_MS, type Dollar, type On } from "../cockpit-bridge/hooks/register.ts";

// ---- 偽の mods API ----

type Call = { url: string; init: Record<string, unknown> };

function fakeDollar(fetchImpl: (url: string, init: any) => Promise<{ status: number; ok: boolean; text: string }>) {
  const submitted: string[] = [];
  const timers: Array<{ ms: number; fn: () => void }> = [];
  const $: Dollar = {
    http: { fetch: fetchImpl },
    prompt: { submit: async ({ text }) => void submitted.push(text) },
    session: { id: async () => "session-1", cwd: async () => "/work/demo" },
    clock: { after: (ms, fn) => (timers.push({ ms, fn }), { cancel() {} }) },
  };
  return { $, submitted, timers };
}

function loadHooks(options?: { socketPath?: string }) {
  const hooks = new Map<string, Function>();
  const on = ((event: string, hook: Function) => void hooks.set(event, hook)) as unknown as On;
  register(on, options);
  return hooks;
}

const passThrough = (result: unknown) => async () => result;

// ---- 純粋関数 ----

test("envelope は cockpit が読む形になる", () => {
  const text = envelope("s", "/w", { kind: "tool.done", tool: "Bash", callId: "c", ok: true });
  assert.deepEqual(JSON.parse(text), { session: { id: "s", cwd: "/w" }, event: { kind: "tool.done", tool: "Bash", callId: "c", ok: true } });
});

test("inboxUrl はセッションIDをエスケープする", () => {
  assert.match(inboxUrl("a b&c"), /session=a%20b%26c&wait=\d+$/);
});

test("parseInbox は文字列メッセージだけを取り出す", () => {
  assert.deepEqual(parseInbox('{"messages":["a"," ",1,"b"]}'), ["a", "b"]);
  assert.deepEqual(parseInbox("not json"), []);
  assert.deepEqual(parseInbox('{"messages":"x"}'), []);
  assert.deepEqual(parseInbox("null"), []);
});

// ---- フックの配線 ----

test("各フックは next の結果をそのまま返し、イベントを送る", async () => {
  const calls: Call[] = [];
  const { $ } = fakeDollar(async (url, init) => {
    calls.push({ url, init });
    // 受け箱は空のまま返す（ポンプを1周で止めるため、タイマーは実行しない）。
    return { status: url.includes("/inbox") ? 200 : 204, ok: true, text: '{"messages":[]}' };
  });
  const hooks = loadHooks({ socketPath: "/tmp/x.sock" });
  assert.deepEqual([...hooks.keys()].sort(), ["agent.spawn", "session.end", "session.start", "tool.call", "turn.complete"]);

  const spawnResult = { model: "claude-haiku-5-5", agentId: "agent-1" };
  assert.equal(await hooks.get("agent.spawn")!($, { subagentType: "Explore", description: "調査", model: "haiku" }, passThrough(spawnResult)), spawnResult);
  const toolResult = { result: {}, isError: true };
  assert.equal(await hooks.get("tool.call")!($, { tool: "Bash", tool_use_id: "t1", agentId: "agent-1" }, passThrough(toolResult)), toolResult);
  await hooks.get("turn.complete")!($, { reason: "answer", durationMs: 1200, agentId: "agent-1" }, passThrough({}));

  const events = calls.filter((c) => c.url.endsWith("/events"));
  assert.ok(events.every((c) => c.init.socketPath === "/tmp/x.sock" && c.init.method === "POST"));
  assert.deepEqual(
    events.map((c) => JSON.parse(c.init.body as string).event),
    [
      { kind: "agent.spawn", agentId: "agent-1", agentType: "Explore", description: "調査", model: "claude-haiku-5-5" },
      { kind: "tool.call", agentId: "agent-1", tool: "Bash", callId: "t1" },
      { kind: "tool.done", agentId: "agent-1", tool: "Bash", callId: "t1", ok: false },
      { kind: "turn.complete", agentId: "agent-1", reason: "answer", durationMs: 1200 },
    ],
  );
  assert.deepEqual(JSON.parse(events[0].init.body as string).session, { id: "session-1", cwd: "/work/demo" });
});

test("拒否されたサブエージェント起動は送らず、拒否されたツールは NG として送る", async () => {
  const bodies: any[] = [];
  const { $ } = fakeDollar(async (url, init) => {
    if (url.endsWith("/events")) bodies.push(JSON.parse(init.body).event);
    return { status: 200, ok: true, text: '{"messages":[]}' };
  });
  const hooks = loadHooks();
  await hooks.get("agent.spawn")!($, { subagentType: "x", description: "" }, passThrough({ deny: "no" }));
  await hooks.get("tool.call")!($, { tool: "Bash", tool_use_id: "t" }, passThrough({ deny: "blocked" }));
  assert.deepEqual(bodies.map((b) => [b.kind, b.ok]), [["tool.call", undefined], ["tool.done", false]]);
});

test("cockpit が止まっていてもフックは失敗しない", async () => {
  const { $, timers } = fakeDollar(async () => {
    throw new Error("ENOENT");
  });
  const hooks = loadHooks();
  const r = { cwd: "/w" };
  assert.equal(await hooks.get("session.start")!($, { cwd: "/w", isInteractive: true }, passThrough(r)), r);
  // ポンプは失敗後、間を空けて再試行を予約する。
  await new Promise((res) => setTimeout(res, 10));
  assert.deepEqual(timers.map((t) => t.ms), [RETRY_MS]);
});

test("受け箱のメッセージはプロンプトとして送り込まれ、ポンプは1本だけ動く", async () => {
  let polls = 0;
  const { $, submitted, timers } = fakeDollar(async (url) => {
    if (url.includes("/inbox")) {
      polls++;
      return { status: 200, ok: true, text: '{"messages":["テストを書いて","続けて"]}' };
    }
    return { status: 204, ok: true, text: "" };
  });
  const hooks = loadHooks();
  await hooks.get("session.start")!($, { cwd: "/w", isInteractive: true }, passThrough({}));
  await hooks.get("turn.complete")!($, { reason: "answer", durationMs: 1 }, passThrough({}));
  await new Promise((res) => setTimeout(res, 10));
  assert.equal(polls, 1);
  assert.deepEqual(submitted, ["テストを書いて", "続けて"]);
  assert.deepEqual(timers.map((t) => t.ms), [0]);
});

// ---- 本物の cockpit との通し ----

const here = dirname(fileURLToPath(import.meta.url));
const binary = process.env.COCKPIT_BIN || join(here, "..", "..", "bin", "cockpit");
const missing = !existsSync(binary) && !process.env.CI && "先に go build -o bin/cockpit ./cmd/cockpit してください";

/** Node の http で、Unix ソケット越しに mod の `$.http.fetch` を再現する。 */
function socketFetch(socketPath: string) {
  return (url: string, init: any = {}) =>
    new Promise<{ status: number; ok: boolean; text: string }>((resolve, reject) => {
      const u = new URL(url);
      const req = http.request(
        { socketPath, path: u.pathname + u.search, method: init.method ?? "GET", headers: init.headers, timeout: init.timeoutMs },
        (res) => {
          let text = "";
          res.setEncoding("utf8");
          res.on("data", (c) => (text += c));
          res.on("end", () => resolve({ status: res.statusCode!, ok: res.statusCode! < 300, text }));
        },
      );
      req.on("error", reject);
      req.on("timeout", () => req.destroy(new Error("timeout")));
      req.end(init.body);
    });
}

test("本物の cockpit と通しでやり取りできる", { skip: missing }, async () => {
  const socketPath = join(tmpdir(), `cockpit-e2e-${process.pid}.sock`);
  const tui = spawn(binary, ["--headless", "--socket", socketPath], { stdio: ["pipe", "pipe", "inherit"] });
  let output = "";
  let stopped = false;
  tui.stdout.setEncoding("utf8");
  tui.stdout.on("data", (c) => (output += c));
  const waitFor = async (pattern: RegExp, ms = 5000) => {
    const end = Date.now() + ms;
    while (!pattern.test(output)) {
      if (Date.now() > end) throw new Error(`timed out waiting for ${pattern}; output:\n${output}`);
      await new Promise((r) => setTimeout(r, 20));
    }
  };
  try {
    await waitFor(/待ち受け中/);
    const submitted: string[] = [];
    const $: Dollar = {
      http: { fetch: socketFetch(socketPath) },
      prompt: { submit: async ({ text }) => void submitted.push(text) },
      session: { id: async () => "e2e-session", cwd: async () => "/work/cockpit" },
      // 本物と同じく、予約された次の周回を実際に回す（テスト終了後は止める）。
      clock: {
        after: (ms, fn) => {
          if (stopped) return { cancel() {} };
          const t = setTimeout(fn, ms);
          return { cancel: () => clearTimeout(t) };
        },
      },
    };
    const hooks = loadHooks({ socketPath });

    await hooks.get("session.start")!($, { cwd: "/work/cockpit", isInteractive: true }, passThrough({}));
    await hooks.get("agent.spawn")!($, { subagentType: "Explore", description: "コードを調べる" }, passThrough({ model: "haiku", agentId: "agent-9" }));
    await waitFor(/サブエージェント起動 Explore \(haiku\)/);

    tui.stdin.write("ログイン機能を追加して\n");
    const end = Date.now() + 5000;
    while (submitted.length === 0 && Date.now() < end) await new Promise((r) => setTimeout(r, 20));
    assert.deepEqual(submitted, ["ログイン機能を追加して"]);
  } finally {
    stopped = true;
    tui.stdin.end();
    await new Promise((r) => tui.once("exit", r));
  }
  assert.equal(existsSync(socketPath), false, "cockpit は終了時にソケットを片付ける");
});
