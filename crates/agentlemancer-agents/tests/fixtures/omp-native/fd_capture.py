#!/usr/bin/env python3
"""Arc 13 criterion 16a native capture — run ONCE by the architect, output committed.

Every scenario launches its OWN omp process on its OWN private PTY (`pty.fork`: setsid +
controlling tty, no WezTerm) under ONE mktemp HOME / PI_CODING_AGENT_DIR — never the
operator's — so `--resume` can name a Session an earlier scenario wrote. At each decisive
moment it records, per pid, the depth-2/depth-3 `.jsonl` files among `/proc/<pid>/fd` (relative
to the agent root) and the Session that moment is EXPECTED to own, derived independently of the
fds: from the depth-2 files that appeared on disk since the step before (or, for a resume, the
id on the command line). The replay test (crates/agentlemancer/tests/omp_fd_corroboration.rs) feeds
each record through both production probe shapes and the classifier.

Interactive scenarios (typed into omp's TUI): fresh, `--resume`, `/new`, and the move-off — a
second process `--resume`s a Session the first still holds, then the first closes it (`/exit`).
The TUI `/branch` selector rewinds in place instead of writing a new file (measured while
writing this script), so `branch`, `fork` and the task subagent run in `omp --mode rpc` — still
its own process on its own raw private PTY. Stub-only disclosure: none.

Usage: fd_capture.py <base-url> <model-id> <out-dir>
"""
import json, os, pathlib, pty, re, select, subprocess, sys, tempfile, termios, time, tty, fcntl, struct

base_url, model, out = sys.argv[1:4]
out = pathlib.Path(out)
root = pathlib.Path(tempfile.mkdtemp(prefix="omp-fd-capture-"))
home, agent, proj = root / "home", root / "home/.omp/agent", root / "proj"
for d in (home, agent, proj):
    d.mkdir(parents=True, exist_ok=True)
(agent / "config.yml").write_text("setupVersion: 2\nmemory:\n  backend: off\n")
(agent / "models.yml").write_text(
    f"providers:\n  native:\n    baseUrl: {base_url}\n    api: openai-completions\n"
    f"    apiKey: none\n    models:\n      - id: {model}\n        name: {model}\n"
    f"        reasoning: false\n        input: [text]\n"
)
env = {"HOME": str(home), "PI_CODING_AGENT_DIR": str(agent), "PATH": "/usr/local/bin:/usr/bin:/bin",
       "TMPDIR": str(root), "XDG_DATA_HOME": str(root / "xdg"), "XDG_CONFIG_HOME": str(root / "xdgc"),
       "OMP_SKIP_SETUP": "1", "TERM": "xterm-256color"}
MODEL = ["--model", f"native/{model}", "--thinking", "off"]
OSC = re.compile(rb"\x1b\]0;([^\x07\x1b]*)(?:\x07|\x1b\\)")


class Proc:
    """One omp on one private PTY."""

    def __init__(self, label, argv, raw=False):
        pid, fd = pty.fork()
        if pid == 0:
            try:
                fcntl.ioctl(0, termios.TIOCSWINSZ, struct.pack("HHHH", 50, 160, 0, 0))
                if raw:
                    tty.setraw(0)
                os.chdir(proj)
                os.execvpe(argv[0], argv, env)
            finally:
                os._exit(127)
        self.label, self.argv, self.pid, self.fd = label, argv, pid, fd
        self.buf, self.scan, self.titles, self.alive, self.lines = b"", 0, [], True, b""

    def pump(self, seconds):
        end = time.time() + seconds
        while time.time() < end and self.alive:
            r, _, _ = select.select([self.fd], [], [], 0.05)
            if not r:
                continue
            try:
                data = os.read(self.fd, 65536)
            except OSError:
                data = b""
            if not data:
                self.alive = False
                break
            self.buf += data
            self.lines += data
            for m in OSC.finditer(self.buf, self.scan):
                self.titles.append(m.group(1).decode("utf-8", "replace"))
                self.scan = m.end()

    def type(self, text):
        os.write(self.fd, text.encode())
        self.pump(0.4)
        os.write(self.fd, b"\r")

    def ready(self):
        end = time.time() + 60
        while time.time() < end and not any(t.startswith("π >") for t in self.titles):
            self.pump(0.2)
        if not any(t.startswith("π >") for t in self.titles):
            raise SystemExit(f"{self.label}: never idle")
        self.pump(1.0)

    def turn(self, text, timeout=300):
        """Submit; wait for a non-idle π title, then an idle one."""
        start = len(self.titles)
        self.type(text)
        end, busy = time.time() + timeout, None
        while time.time() < end and self.alive:
            self.pump(0.2)
            if busy is None:
                busy = next((start + i for i, t in enumerate(self.titles[start:])
                             if t.startswith("π") and not t.startswith("π >")), None)
            if busy is not None and any(t.startswith("π >") for t in self.titles[busy:]):
                self.pump(1.5)
                return
        raise SystemExit(f"{self.label}: turn timeout on {text!r}: {self.buf[-400:]!r}")

    def rpc(self, cmd, until=None, timeout=300):
        cmd = dict(cmd, id=f"{self.label}{time.time_ns()}")
        os.write(self.fd, (json.dumps(cmd) + "\n").encode())
        end, resp = time.time() + timeout, None
        while time.time() < end and self.alive:
            while b"\n" in self.lines:
                line, self.lines = self.lines.split(b"\n", 1)
                try:
                    msg = json.loads(line.strip().decode("utf-8", "replace"))
                except ValueError:
                    continue
                if msg.get("type") == "response" and msg.get("id") == cmd["id"]:
                    resp = msg
                    if until is None:
                        return resp
                if until and msg.get("type") == until:
                    self.pump(1.5)
                    return resp or msg
            self.pump(0.2)
        raise SystemExit(f"{self.label}: rpc timeout on {cmd}")

    def exit(self):
        self.type("/exit")
        end = time.time() + 60
        while time.time() < end and self.alive:
            self.pump(0.2)
        os.waitpid(self.pid, 0)

    def fds(self):
        found = []
        for fd in os.listdir(f"/proc/{self.pid}/fd"):
            try:
                target = os.readlink(f"/proc/{self.pid}/fd/{fd}")
            except OSError:
                continue
            if target.startswith(str(agent / "sessions")) and target.endswith(".jsonl"):
                found.append(os.path.relpath(target, agent))
        return sorted(set(found))


def depth2():
    return {p.name.split("_", 1)[1][: -len(".jsonl")] for p in agent.glob("sessions/*/*.jsonl")}


seen = set()


def appeared():
    """The one depth-2 Session that appeared on disk since the last call (None if none)."""
    global seen
    now = depth2()
    new = sorted(now - seen)
    seen = now
    if len(new) > 1:
        raise SystemExit(f"more than one new Session file: {new}")
    return new[0] if new else None


steps = []


def record(scenario, proc, expect, session, argv_session=None):
    steps.append({"scenario": scenario, "process": proc.label,
                  "mode": "rpc" if "rpc" in proc.argv else "interactive",
                  "argv_session": argv_session, "expect": expect, "session": session,
                  "open": proc.fds()})


# Fresh (interactive): no file before the first reply, not held until the second write.
a = Proc("A", ["omp", *MODEL])
a.ready()
record("fresh-before-prompt", a, "none", None)
a.turn("Reply with exactly the word: alpha")
fresh = appeared()
record("fresh-after-first-reply", a, "none", fresh)
a.turn("Reply with exactly the word: beta")
record("fresh-after-second-reply", a, "owns", fresh)

# Move-off (interactive): B resumes the Session A still holds; B's first write moves it off to a
# new file while its argv still names the old one; then A closes it (/exit).
b = Proc("B", ["omp", "--resume", fresh, *MODEL])
b.ready()
record("move-off-second-before-reply", b, "none", None, fresh)
record("move-off-first-holds", a, "owns", fresh)
b.turn("Reply with exactly the word: gamma")
moved = appeared()
assert moved and moved != fresh, (moved, fresh)
record("move-off-second-after-reply", b, "owns", moved, fresh)
record("move-off-first-still-holds", a, "owns", fresh)
a.exit()
record("move-off-after-first-closes", b, "owns", moved, fresh)

# /new (interactive, in B): the new file is materialised and held at once; argv still stale.
b.type("/new")
b.pump(3.0)
new = appeared()
record("new-switch", b, "owns", new, fresh)
b.exit()

# --resume (interactive): nothing held before the reply; the SAME id after it.
r = Proc("R", ["omp", "--resume", fresh, *MODEL])
r.ready()
record("resume-before-reply", r, "none", None, fresh)
r.turn("Reply with exactly the word: delta")
assert appeared() is None
record("resume-after-reply", r, "owns", fresh, fresh)
r.exit()

# branch, fork, task subagent (rpc on its own raw private PTY).
p = Proc("P", ["omp", "--mode", "rpc", "--resume", fresh, *MODEL], raw=True)
# tty.setraw flushes pending input (TCSAFLUSH): write nothing before omp's `ready` frame.
end = time.time() + 60
while time.time() < end and b'"type":"ready"' not in p.buf:
    p.pump(0.2)
state = p.rpc({"type": "get_state"})["data"]
assert state.get("sessionId") == fresh, state
entries = p.rpc({"type": "get_entries"})["data"]
user_entry = next(e["id"] for e in entries.get("entries", entries if isinstance(entries, list) else [])
                  if e.get("type") == "message" and e.get("message", {}).get("role") == "user")
p.rpc({"type": "branch", "entryId": user_entry})
p.pump(1.5)
branched = appeared()
record("branch-before-reply", p, "none", branched, fresh)
p.rpc({"type": "prompt", "message": "Reply with exactly the word: epsilon"}, until="agent_end")
assert appeared() is None
record("branch-after-reply", p, "owns", branched, fresh)
p.rpc({"type": "fork"})
p.pump(1.5)
forked = appeared()
record("fork-before-reply", p, "none", forked, fresh)
p.rpc({"type": "prompt", "message": "Reply with exactly the word: zeta"}, until="agent_end")
record("fork-after-reply", p, "owns", forked, fresh)
p.rpc({"type": "prompt", "message": "Use the task tool exactly once to run one subagent whose "
       "only job is to reply with the word: eta. Then reply: done"}, until="agent_end", timeout=600)
record("task-subagent", p, "owns", forked, fresh)
os.close(p.fd)
os.waitpid(p.pid, 0)

for s in steps:
    print(s["scenario"], s["process"], s["expect"], s["session"], s["open"], file=sys.stderr)
out.mkdir(parents=True, exist_ok=True)
(out / "fd-capture.json").write_text(json.dumps({
    "omp": subprocess.run(["omp", "--version"], capture_output=True, text=True, env=env).stdout.strip(),
    "captured": "fd_capture.py: one process per scenario on its own private PTY; open = depth-2/3 "
                ".jsonl fds of that pid, relative to the agent root",
    "steps": steps}, indent=1) + "\n")
print(root)
