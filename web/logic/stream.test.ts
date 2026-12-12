import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { BACKOFF_MS, DISPLACED_RETRY_MS, MAX_SCOPES, backoff, initial, loginUrl, scopeKey, scopeList, step, streamUrl, type Effect, type Input, type Stream } from "./stream";

const id = (n: number) => `00000000-0000-4000-8000-${String(n).padStart(12, "0")}`;

describe("the scope list", () => {
  it("has the page first, then the dynamic scopes, then the sidebar", () => {
    expect(scopeList([id(1)], [id(2)], [id(3)])).toEqual([id(1), id(2), id(3)]);
  });
  it("has each scope once", () => {
    expect(scopeList([id(1), id(1)], [id(2), id(1)], [id(2), id(3)])).toEqual([id(1), id(2), id(3)]);
  });
  it("takes ids only", () => {
    expect(scopeList(["", "inbox", id(1), "x&scope=y", "ABCDEF00-0000-4000-8000-000000000002", id(2) + "0"], [], [])).toEqual([id(1)]);
  });
  it("is capped, and the cap cuts the sidebar last", () => {
    const tree = Array.from({ length: 150 }, (_, i) => id(1000 + i));
    const list = scopeList([id(1)], [id(2), id(3)], tree);
    expect(list).toHaveLength(MAX_SCOPES);
    expect(list.slice(0, 3)).toEqual([id(1), id(2), id(3)]);
    expect(list[99]).toBe(id(1096));
    const many = Array.from({ length: 120 }, (_, i) => id(i));
    expect(scopeList(many, [id(500)], [id(600)])).toEqual(many.slice(0, 100));
  });
  it("is identified whatever its order", () => {
    expect(scopeKey([id(2), id(1)])).toBe(scopeKey([id(1), id(2)]));
    expect(scopeKey([])).toBe("");
    const list = [id(2), id(1)];
    scopeKey(list);
    expect(list).toEqual([id(2), id(1)]);
  });
  it("becomes the address of the stream", () => {
    expect(streamUrl(scopeKey([id(2), id(1)]))).toBe(`/events?scope=${id(1)}&scope=${id(2)}`);
    // With the id of the last event seen, when it is one.
    expect(streamUrl(id(1), "18c2a-42")).toBe(`/events?scope=${id(1)}&last=18c2a-42`);
    for (const bad of ["", "42", "x-1", "18c2a-", "18c2a-4&scope=1", "18C2A-4"]) expect(streamUrl(id(1), bad)).toBe(`/events?scope=${id(1)}`);
  });
});

/** Runs the machine as live.ts does, with a clock, and notes what it did. */
class Rig {
  state: Stream = initial();
  log: string[] = [];
  opens: number[] = [];
  private timer: ReturnType<typeof setTimeout> | undefined;
  private back: ReturnType<typeof setTimeout> | undefined;
  private t0 = Date.now();

  send(input: Input) {
    const [next, effects] = step(this.state, input);
    this.state = next;
    for (const e of effects) this.run(e);
  }
  private run(e: Effect) {
    this.log.push(e.do === "wait" || e.do === "return-later" ? `${e.do} ${e.ms}` : e.do);
    if (e.do === "open") {
      clearTimeout(this.timer);
      this.opens.push(Date.now() - this.t0);
    } else if (e.do === "close") clearTimeout(this.timer);
    else if (e.do === "wait") {
      clearTimeout(this.timer);
      this.timer = setTimeout(() => this.send({ type: "timer" }), e.ms);
    } else if (e.do === "return-later") {
      clearTimeout(this.back);
      this.back = setTimeout(() => this.send({ type: "return" }), e.ms);
    }
  }
  /** An attempt fails: the stream is refused and the check says `status`. */
  fail(status = 503) {
    this.send({ type: "error", closed: true });
    this.send({ type: "status", status });
  }
  take(): string[] {
    const l = this.log;
    this.log = [];
    return l;
  }
}

describe("the stream", () => {
  beforeEach(() => {
    vi.useFakeTimers();
  });
  afterEach(() => {
    vi.useRealTimers();
  });

  const opened = () => {
    const r = new Rig();
    r.send({ type: "scopes", key: "a" });
    r.send({ type: "opened" });
    r.take();
    return r;
  };

  it("opens when there are scopes and tells the listeners", () => {
    const r = new Rig();
    r.send({ type: "scopes", key: "a" });
    expect(r.state.phase).toBe("connecting");
    r.send({ type: "opened" });
    expect(r.state.phase).toBe("open");
    expect(r.take()).toEqual(["open", "ok", "opened"]);
  });
  it("stays closed without scopes, and closes when the last one goes", () => {
    const r = new Rig();
    r.send({ type: "scopes", key: "" });
    expect(r.take()).toEqual([]);
    r.send({ type: "scopes", key: "a" });
    r.send({ type: "scopes", key: "" });
    expect(r.state.phase).toBe("idle");
    expect(r.take()).toEqual(["open", "close"]);
  });
  it("reopens when the scopes change, and not when they are the same", () => {
    const r = opened();
    r.send({ type: "scopes", key: "a" });
    expect(r.take()).toEqual([]);
    r.send({ type: "scopes", key: "a,b" });
    expect(r.take()).toEqual(["open"]);
    expect(r.state.phase).toBe("connecting");
  });

  it("lets the browser retry a stream that broke off, and refetches when it is back", () => {
    const r = opened();
    r.send({ type: "error", closed: false });
    expect(r.state.phase).toBe("connecting");
    expect(r.take()).toEqual(["trouble"]);
    r.send({ type: "opened" });
    expect(r.take()).toEqual(["ok", "opened", "resync"]);
    expect(r.state.missed).toBe(false);
  });
  it("a stream that opens with the id of the last event is caught up by the server: no refetch of everything", () => {
    const r = new Rig();
    r.send({ type: "scopes", key: "a" });
    r.send({ type: "opened", caught: false });
    r.take();
    r.send({ type: "error", closed: false });
    expect(r.state.missed).toBe(true);
    r.take();
    r.send({ type: "opened", caught: true });
    expect(r.take()).toEqual(["ok"]);
    expect(r.state).toMatchObject({ phase: "open", missed: false, failures: 0 });
  });

  it("backs off: each failed attempt in a row waits longer, up to the cap", () => {
    const r = new Rig();
    r.send({ type: "scopes", key: "a" });
    for (let i = 0; i < 8; i++) {
      r.fail();
      expect(r.state.phase).toBe("waiting");
      vi.advanceTimersByTime(backoff(i) - 1);
      expect(r.opens).toHaveLength(i + 1);
      vi.advanceTimersByTime(1);
      expect(r.opens).toHaveLength(i + 2);
      expect(r.state.phase).toBe("connecting");
    }
    const gaps = r.opens.slice(1).map((t, i) => t - r.opens[i]);
    expect(gaps).toEqual([1000, 2000, 4000, 8000, 15_000, 30_000, 30_000, 30_000]);
  });
  it("never waits longer than the cap, and never less than the first wait", () => {
    expect(backoff(0)).toBe(BACKOFF_MS[0]);
    expect(backoff(-3)).toBe(BACKOFF_MS[0]);
    expect(backoff(1000)).toBe(30_000);
    for (let i = 1; i < BACKOFF_MS.length; i++) expect(BACKOFF_MS[i]).toBeGreaterThan(BACKOFF_MS[i - 1]);
  });
  it("starts the back-off anew after a stream that opened", () => {
    const r = new Rig();
    r.send({ type: "scopes", key: "a" });
    r.fail();
    vi.advanceTimersByTime(1000);
    r.fail();
    vi.advanceTimersByTime(2000);
    r.send({ type: "opened" });
    expect(r.state.failures).toBe(0);
    r.take();
    r.fail();
    expect(r.take()).toEqual(["trouble", "close", "check", "wait 1000"]);
  });
  it("also backs off when the server cannot be reached at all", () => {
    const r = opened();
    r.fail(0);
    expect(r.take()).toEqual(["trouble", "close", "check", "wait 1000"]);
  });
  it("does not open early when the same scopes are asked for during a wait", () => {
    const r = new Rig();
    r.send({ type: "scopes", key: "a" });
    r.fail();
    r.send({ type: "scopes", key: "a" });
    expect(r.opens).toHaveLength(1);
    vi.advanceTimersByTime(1000);
    expect(r.opens).toHaveLength(2);
  });
  it("opens at once when the scopes change during a wait, and the wait is over", () => {
    const r = new Rig();
    r.send({ type: "scopes", key: "a" });
    r.fail();
    r.send({ type: "scopes", key: "a,b" });
    expect(r.opens).toHaveLength(2);
    vi.advanceTimersByTime(60_000);
    expect(r.opens).toHaveLength(2);
  });
  it("tries at once when the network is back, and counts anew", () => {
    const r = new Rig();
    r.send({ type: "scopes", key: "a" });
    r.fail();
    vi.advanceTimersByTime(1000);
    r.fail();
    r.send({ type: "online" });
    expect(r.state).toMatchObject({ phase: "connecting", failures: 0 });
    expect(r.opens).toHaveLength(3);
    vi.advanceTimersByTime(60_000);
    expect(r.opens).toHaveLength(3);
  });
  it("ignores a timer, a status and an error that come at the wrong time", () => {
    const r = opened();
    r.send({ type: "timer" });
    r.send({ type: "status", status: 401 });
    expect(r.state.phase).toBe("open");
    const idle = new Rig();
    idle.send({ type: "error", closed: true });
    idle.send({ type: "opened" });
    idle.send({ type: "replaced" });
    idle.send({ type: "online" });
    idle.send({ type: "return" });
    idle.send({ type: "resume" });
    expect(idle.state).toEqual(initial());
    expect(idle.take()).toEqual([]);
  });

  it("goes to the login page when the check says 401", () => {
    const r = opened();
    r.send({ type: "error", closed: true });
    expect(r.state.phase).toBe("checking");
    r.send({ type: "status", status: 401 });
    expect(r.state.phase).toBe("signed-out");
    expect(r.take()).toEqual(["trouble", "close", "check", "login"]);
  });
  it("does nothing more once signed out", () => {
    const r = opened();
    r.fail(401);
    r.take();
    for (const input of [{ type: "scopes", key: "b" }, { type: "online" }, { type: "timer" }, { type: "suspend" }, { type: "resume" }, { type: "return" }, { type: "opened" }] as Input[]) r.send(input);
    vi.advanceTimersByTime(120_000);
    expect(r.take()).toEqual([]);
    expect(r.state.phase).toBe("signed-out");
  });
  it("sends the browser back to where it was", () => {
    expect(loginUrl("/s/abc?view=1&x=a b")).toBe("/login?next=%2Fs%2Fabc%3Fview%3D1%26x%3Da%20b");
  });

  it("gives way when it is displaced and returns after a while", () => {
    const r = opened();
    r.send({ type: "replaced" });
    expect(r.state.phase).toBe("displaced");
    expect(r.take()).toEqual(["close", `return-later ${DISPLACED_RETRY_MS}`]);
    r.send({ type: "scopes", key: "a,b" });
    r.send({ type: "online" });
    expect(r.take()).toEqual([]);
    vi.advanceTimersByTime(DISPLACED_RETRY_MS);
    expect(r.take()).toEqual(["open"]);
    expect(r.state.key).toBe("a,b");
    r.send({ type: "opened" });
    expect(r.take()).toEqual(["ok", "opened", "resync"]);
  });
  it("returns at once when the displaced page is used", () => {
    const r = opened();
    r.send({ type: "replaced" });
    r.take();
    r.send({ type: "return" });
    expect(r.take()).toEqual(["open"]);
  });
  it("gives the stream up when the page is hidden for good and takes it again when shown", () => {
    const r = opened();
    r.send({ type: "suspend" });
    expect(r.state).toMatchObject({ phase: "suspended", missed: true });
    r.send({ type: "scopes", key: "a,b" });
    r.send({ type: "suspend" });
    expect(r.take()).toEqual(["close"]);
    r.send({ type: "resume" });
    expect(r.take()).toEqual(["open"]);
    r.send({ type: "opened" });
    expect(r.take()).toEqual(["ok", "opened", "resync"]);
  });
  it("a suspended page without scopes missed nothing and stays closed", () => {
    const r = new Rig();
    r.send({ type: "suspend" });
    expect(r.state.missed).toBe(false);
    r.send({ type: "resume" });
    expect(r.state.phase).toBe("idle");
  });
  it("a displaced page that is suspended comes back with a stream", () => {
    const r = opened();
    r.send({ type: "replaced" });
    r.send({ type: "suspend" });
    r.send({ type: "resume" });
    expect(r.state.phase).toBe("connecting");
  });
});
