// SPDX-License-Identifier: AGPL-3.0-only

// cockpit-bridge: Claude Code のセッションを cockpit（TUI）につなぐ mod。
// - セッションで起きたこと（サブエージェントの起動、ツールの実行、ターンの終了）を cockpit に送る
// - cockpit で打ったメッセージを受け取り、このセッションのプロンプトとして送り込む
// 通信は cockpit が開く Unix ソケット上の HTTP。外部モジュールには依存しない。

export const DEFAULT_SOCKET = "/tmp/cockpit.sock";
/** cockpit 側のロングポーリング待ち時間。cockpit の上限（60秒）より短く。 */
export const POLL_WAIT_MS = 25_000;
const POLL_TIMEOUT_MS = POLL_WAIT_MS + 10_000;
/** イベント送信のタイムアウト。cockpit が止まっていてもセッションを待たせない。 */
const SEND_TIMEOUT_MS = 1_000;
/** cockpit に届かないときの再試行間隔。 */
export const RETRY_MS = 5_000;

// ---- 使う分だけの mods API の型（型定義ファイルへの依存を持たないため） ----

type FetchInit = { method?: string; headers?: Record<string, string>; body?: string; socketPath?: string; timeoutMs?: number };
type FetchResult = { status: number; ok: boolean; text: string };
type Timer = { cancel(): void };

export type Dollar = {
  http: { fetch(url: string, init?: FetchInit): Promise<FetchResult> };
  prompt: { submit(args: { text: string }): Promise<unknown> };
  session: { id(): Promise<string>; cwd(): Promise<string> };
  clock: { after(ms: number, fn: () => void): Timer };
};

type Hook<E, R> = ($: Dollar, e: E, next: (e: E) => Promise<R>) => Promise<R>;
type Denied = { deny?: string };

type SessionStartInput = { cwd: string; isInteractive: boolean };
type AgentSpawnInput = { subagentType: string; description: string; model?: string; parentAgentId?: string };
type AgentSpawnResult = Denied & { model?: string; agentId?: string };
type ToolCallInput = { tool: string; tool_use_id: string; agentId?: string };
type ToolCallResult = Denied & { isError?: boolean };
type TurnCompleteInput = { reason: string; durationMs: number; agentId?: string };

export type On = {
  (event: "session.start", hook: Hook<SessionStartInput, unknown>): unknown;
  (event: "session.end", hook: Hook<unknown, unknown>): unknown;
  (event: "agent.spawn", hook: Hook<AgentSpawnInput, AgentSpawnResult>): unknown;
  (event: "tool.call", hook: Hook<ToolCallInput, ToolCallResult>): unknown;
  (event: "turn.complete", hook: Hook<TurnCompleteInput, unknown>): unknown;
};

export type Options = { socketPath?: string };

// ---- cockpit との電文（cockpit の internal/event/event.go と対応） ----

export type BridgeEvent =
  | { kind: "session.start"; interactive: boolean }
  | { kind: "session.end" }
  | { kind: "agent.spawn"; agentId?: string; parentId?: string; agentType: string; description: string; model?: string }
  | { kind: "tool.call"; agentId?: string; tool: string; callId: string }
  | { kind: "tool.done"; agentId?: string; tool: string; callId: string; ok: boolean }
  | { kind: "turn.complete"; agentId?: string; reason: string; durationMs: number };

export function envelope(sessionId: string, cwd: string, event: BridgeEvent): string {
  return JSON.stringify({ session: { id: sessionId, cwd }, event });
}

export function inboxUrl(sessionId: string): string {
  return `http://localhost/inbox?session=${encodeURIComponent(sessionId)}&wait=${POLL_WAIT_MS}`;
}

/** 受け箱の応答から、送り込むメッセージを取り出す。形が違えば何も送らない。 */
export function parseInbox(text: string): string[] {
  try {
    const body: unknown = JSON.parse(text);
    if (typeof body !== "object" || body === null) return [];
    const messages = (body as { messages?: unknown }).messages;
    if (!Array.isArray(messages)) return [];
    return messages.filter((m): m is string => typeof m === "string" && m.trim() !== "");
  } catch {
    return [];
  }
}

function denied(r: unknown): boolean {
  return typeof r === "object" && r !== null && typeof (r as Denied).deny === "string";
}

// Claude Code は、$ を受け取る関数がファイルの最上位に宣言されていることを求める（入れ子の関数には渡せない）。

async function send($: Dollar, socketPath: string, event: BridgeEvent): Promise<void> {
  try {
    const [id, cwd] = await Promise.all([$.session.id(), $.session.cwd()]);
    await $.http.fetch("http://localhost/events", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: envelope(id, cwd, event),
      socketPath,
      timeoutMs: SEND_TIMEOUT_MS,
    });
  } catch {
    // cockpit が起動していないときは黙って捨てる。セッションの邪魔をしない。
  }
}

/** cockpit からのメッセージを1回待ち、次の待ちを予約する。 */
async function poll($: Dollar, socketPath: string): Promise<void> {
  let delay = 0;
  try {
    const id = await $.session.id();
    const res = await $.http.fetch(inboxUrl(id), { socketPath, timeoutMs: POLL_TIMEOUT_MS });
    if (res.ok) {
      for (const text of parseInbox(res.text)) {
        // 完了を待たずに次の受信へ。セッションが空けば順に1ターンずつ処理される。
        $.prompt.submit({ text }).catch(() => {});
      }
    } else {
      delay = RETRY_MS;
    }
  } catch {
    delay = RETRY_MS;
  }
  $.clock.after(delay, () => void poll($, socketPath));
}

type Pump = { socketPath: string; running: boolean };

/** cockpit からのメッセージを待ち続ける。1セッションにつき1本だけ。 */
function startPump($: Dollar, pump: Pump): void {
  if (pump.running) return;
  pump.running = true;
  void poll($, pump.socketPath);
}

export function register(on: On, options?: Options): void {
  const socketPath = options?.socketPath || DEFAULT_SOCKET;
  const pump: Pump = { socketPath, running: false };

  on("session.start", async ($, e, next) => {
    const r = await next(e);
    await send($, socketPath, { kind: "session.start", interactive: e.isInteractive });
    startPump($, pump);
    return r;
  });

  on("session.end", async ($, e, next) => {
    const r = await next(e);
    await send($, socketPath, { kind: "session.end" });
    return r;
  });

  on("agent.spawn", async ($, e, next) => {
    const r = await next(e);
    startPump($, pump);
    if (!denied(r)) {
      await send($, socketPath, {
        kind: "agent.spawn",
        agentId: r.agentId,
        parentId: e.parentAgentId,
        agentType: e.subagentType,
        description: e.description,
        model: r.model ?? e.model,
      });
    }
    return r;
  });

  on("tool.call", async ($, e, next) => {
    await send($, socketPath, { kind: "tool.call", agentId: e.agentId, tool: e.tool, callId: e.tool_use_id });
    const r = await next(e);
    await send($, socketPath, {
      kind: "tool.done",
      agentId: e.agentId,
      tool: e.tool,
      callId: e.tool_use_id,
      ok: !denied(r) && r.isError !== true,
    });
    return r;
  });

  on("turn.complete", async ($, e, next) => {
    const r = await next(e);
    startPump($, pump);
    await send($, socketPath, { kind: "turn.complete", agentId: e.agentId, reason: e.reason, durationMs: e.durationMs });
    return r;
  });
}
