#!/usr/bin/env python3
"""Arc 13 native capture (criteria 16a, 16b, 16d) — run ONCE by the architect, output committed.

Drives a REAL `omp --mode rpc` under a mktemp HOME and PI_CODING_AGENT_DIR (never the
operator's), with a models.yml naming an OpenAI-compatible endpoint given on the command line,
and the GENERATED agentlemancer extension installed by the real `agentlemancer integration install omp`
into that mktemp root — its pinned ARGV line re-pointed at a recording stub. Records:

  - 16a (supplementary, one RPC process over pipes — rpc-fd-capture.json; the per-scenario
    private-PTY capture is fd_capture.py's fd-capture.json): after each scenario step, the
    depth-2/depth-3 session files among /proc/<pid>/fd
    (paths relative to the agent root) and the id the step expects to own;
  - 16b: every payload the extension handed the recording reporter;
  - 16d: the resulting session files (copied as fixtures: they hold only this script's prompts
    and the model's replies — no operator content).

Usage: capture.py <agentlemancer-bin> <base-url> <model-id> <out-dir>
"""
import json, os, pathlib, shutil, subprocess, sys, tempfile, time

agentlemancer, base_url, model, out = sys.argv[1:5]
out = pathlib.Path(out)
root = pathlib.Path(tempfile.mkdtemp(prefix="omp-native-"))
home, agent, proj, rec = root / "home", root / "home/.omp/agent", root / "proj", root / "records"
for d in (home, agent, proj, rec):
    d.mkdir(parents=True, exist_ok=True)
(agent / "config.yml").write_text("setupVersion: 2\nmemory:\n  backend: off\n")
(agent / "models.yml").write_text(
    f"providers:\n  native:\n    baseUrl: {base_url}\n    api: openai-completions\n"
    f"    apiKey: none\n    models:\n      - id: {model}\n        name: {model}\n"
    f"        reasoning: false\n        input: [text]\n"
)
env = {"HOME": str(home), "PI_CODING_AGENT_DIR": str(agent), "PATH": "/usr/local/bin:/usr/bin:/bin",
       "TMPDIR": str(root), "XDG_DATA_HOME": str(root / "xdg"), "XDG_CONFIG_HOME": str(root / "xdgc"),
       "AGENTLEMANCER_DATA_DIR": str(root / "agentlemancer-data"), "WEZTERM_PANE": "4242", "OMP_SKIP_SETUP": "1"}
subprocess.run([agentlemancer, "integration", "install", "omp", "--yes"], env=env, check=True,
               stdout=subprocess.DEVNULL)
ext = agent / "extensions/agentlemancer.js"
stub = root / "reporter"
stub.write_text(f"#!/bin/sh\ncat > '{rec}/'$$.part && mv '{rec}/'$$.part '{rec}/'$$.json\n")
stub.chmod(0o755)
lines = ext.read_text().split("\n")
assert lines[1].startswith("const ARGV = "), lines[1]
lines[1] = "const ARGV = " + json.dumps([str(stub)] + json.loads(lines[1][len("const ARGV = "):-1])[1:]) + ";"
ext.write_text("\n".join(lines))

p = subprocess.Popen(["omp", "--mode", "rpc", "--model", f"native/{model}", "--thinking", "off"],
                     cwd=proj, env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                     stderr=subprocess.DEVNULL, text=True, bufsize=1)
seq = 0
def send(cmd, until=None, timeout=240):
    global seq
    seq += 1
    cmd = dict(cmd, id=f"c{seq}")
    p.stdin.write(json.dumps(cmd) + "\n"); p.stdin.flush()
    deadline, resp = time.time() + timeout, None
    while time.time() < deadline:
        line = p.stdout.readline()
        if not line:
            break
        try:
            msg = json.loads(line)
        except ValueError:
            continue
        if msg.get("type") == "response" and msg.get("id") == cmd["id"]:
            resp = msg
            if until is None:
                return resp
        if until and msg.get("type") == until:
            return resp or msg
    raise SystemExit(f"timeout on {cmd}")

def fds():
    found = []
    for fd in os.listdir(f"/proc/{p.pid}/fd"):
        try:
            target = os.readlink(f"/proc/{p.pid}/fd/{fd}")
        except OSError:
            continue
        if target.startswith(str(agent / "sessions")) and target.endswith(".jsonl"):
            found.append(os.path.relpath(target, agent))
    return sorted(set(found))

def state():
    return send({"type": "get_state"})["data"]

steps = []
def snap(name, expect):
    steps.append({"scenario": name, "expect": expect, "open": fds(),
                  "session": state().get("sessionId")})

snap("fresh-before-prompt", "none")
send({"type": "prompt", "message": "Reply with exactly the word: alpha"}, until="agent_end")
snap("after-first-reply", "none")
send({"type": "prompt", "message": "Reply with exactly the word: beta"}, until="agent_end")
first = state()
snap("after-second-reply", "owns-current")
send({"type": "set_session_name", "name": "Native Rename"})
snap("after-rename", "owns-current")
entries = send({"type": "get_entries"})["data"]
user_entry = next(e["id"] for e in entries.get("entries", entries if isinstance(entries, list) else [])
                  if e.get("type") == "message" and e.get("message", {}).get("role") == "user")
send({"type": "new_session"})
snap("after-new-session", "owns-current")
send({"type": "switch_session", "sessionPath": first["sessionFile"]})
snap("after-switch-before-reply", "none")
send({"type": "prompt", "message": "Reply with exactly the word: gamma"}, until="agent_end")
snap("after-switch-reply", "owns-current")
send({"type": "branch", "entryId": user_entry})
snap("after-branch-before-reply", "none")
send({"type": "prompt", "message": "Reply with exactly the word: delta"}, until="agent_end")
send({"type": "prompt", "message": "Reply with exactly the word: epsilon"}, until="agent_end")
snap("after-branch-replies", "owns-current")
send({"type": "fork"})
snap("after-fork-before-reply", "none")
send({"type": "prompt", "message": "Use the task tool exactly once to run one subagent whose "
      "only job is to reply with the word: zeta. Then reply: done"}, until="agent_end", timeout=600)
snap("after-task-subagent", "owns-current")
p.stdin.close()
p.wait(timeout=60)

out.mkdir(parents=True, exist_ok=True)
(out / "rpc-fd-capture.json").write_text(json.dumps({"omp": subprocess.run(
    ["omp", "--version"], capture_output=True, text=True, env=env).stdout.strip(),
    "steps": steps}, indent=1) + "\n")
records = [json.loads(f.read_text()) for f in sorted(rec.glob("*.json"))]
(out / "extension-records.json").write_text(json.dumps(records, indent=1) + "\n")
shutil.copytree(agent / "sessions", out / "agent/sessions", dirs_exist_ok=True)
print(root)
