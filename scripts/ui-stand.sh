#!/bin/bash
# Isolated herdr UI stand for looking at sidebar changes before an install:
# mirror the live agents (session ids, labels, todo marks) into it, capture the screen.
# usage: ui-stand.sh start BIN TERM_WIDTH [SIDEBAR_WIDTH] | capture [ansi] | stop
set -u
H=${HERDR_UI_STAND_DIR:-$HOME/.cache/herdr-ui-stand}
X=$H/xdg; SOCK=tmux-herdr-ui
iso() { env -u HERDR_SOCKET_PATH -u HERDR_PANE_ID -u HERDR_ENV -u HERDR_TAB_ID -u HERDR_WORKSPACE_ID -u HERDR_SCOPED -u HERDR_BIN_PATH XDG_CONFIG_HOME=$X "$@"; }
case "${1:-}" in
start)
  BIN=$2; W=${3:-160}
  SW=${4:-36}; rm -rf "$X"; mkdir -p "$H/bin"; cp /usr/bin/sleep "$H/bin/claude"; mkdir -p "$X/herdr"; sed -e '/^sidebar_\(max_\)\?width *=/d' -e "s/^\[ui\]$/[ui]\nsidebar_width = $SW\nsidebar_max_width = $SW/" ~/.config/herdr/config.toml > "$X/herdr/config.toml"
  herdr agent list > "$H/live-agents.json" 2>/dev/null
  herdr pane list > "$H/live-panes.json" 2>/dev/null; herdr agent labels > "$H/live-labels.json" 2>/dev/null
  tmux -L $SOCK new-session -d -s ui -x "$W" -y 50 "env -u HERDR_SOCKET_PATH -u HERDR_PANE_ID -u HERDR_ENV -u HERDR_TAB_ID -u HERDR_WORKSPACE_ID -u HERDR_SCOPED -u HERDR_BIN_PATH XDG_CONFIG_HOME=$X $BIN"
  for i in $(seq 1 20); do iso "$BIN" pane list >/dev/null 2>&1 && break; timeout 1 tail -f /dev/null; done
  python3 -I - "$BIN" "$X" "$H" <<'PY'
import json, subprocess, sys, os
BIN, X, H = sys.argv[1:4]
env = {k: v for k, v in os.environ.items() if not k.startswith("HERDR_")}; env["XDG_CONFIG_HOME"] = X
run = lambda *a: subprocess.run([BIN, *a], env=env, capture_output=True, text=True)
live = json.load(open(f"{H}/live-panes.json"))["result"]["panes"]
labels = {e["session"]: e["labels"] for e in json.load(open(f"{H}/live-labels.json"))["result"]["entries"]}
agents = [p for p in live if p.get("agent_session")]
first = json.loads(run("pane", "list").stdout)["result"]["panes"][0]["pane_id"]
panes = [first]
for _ in agents[1:]:
    out = run("tab", "create", "--no-focus", "--label", "a")
    try:
        tab = json.loads(out.stdout)["result"]["tab"]["tab_id"]
        ps = json.loads(run("pane", "list").stdout)["result"]["panes"]
        panes.append([q["pane_id"] for q in ps if q["tab_id"] == tab][0])
    except Exception: print("tab failed:", out.stdout[:300], out.stderr[:200]); break
for pane in panes:
    run("pane", "send-text", pane, f"{H}/bin/claude 86400\n")
import time; time.sleep(2)
for pane, p in zip(panes, agents):
    sid = p["agent_session"]["value"]
    run("pane", "report-agent", "--source", "herdr:claude", "--agent", "claude", "--state", "idle", "--agent-session-id", sid, pane)
    login = next(((a.get("insight") or {}).get("login") for a in json.load(open(f"{H}/live-agents.json"))["result"]["agents"] if a["pane_id"] == p["pane_id"]), None) or "claude"
    import glob
    path = (glob.glob(os.path.expanduser(f"~/.claude/projects/*/{sid}.jsonl")) or [None])[0]
    run("pane", "report-agent-session", "--source", "herdr:claude", "--agent", "claude", "--agent-session-id", sid, *(["--agent-session-path", path] if path else []), pane, "--", login, "--resume", sid)
    lab = labels.get(sid) or {}
    args = ["agent", "label", pane]
    for k in ("name", "group", "layer", "role"):
        if lab.get(k): args += [f"--{k}", lab[k]]
    if lab.get("lead"): args.append("--lead")
    if lab.get("pinned"): args.append("--pin")
    if len(args) > 3: run(*args)
    live_agent = next((a for a in json.load(open(f"{H}/live-agents.json"))["result"]["agents"] if a["pane_id"] == p["pane_id"]), {})
    if "todo" in live_agent:
        run("pane", "todo", pane)
        if lab.get("role") != "head": run("agent", "pin", pane)  # what the one-time todo->pin migration does live
print("mirrored", min(len(panes), len(agents)), "agents")
PY
  ;;
capture) timeout 2 tail -f /dev/null; if [ "${2:-}" = ansi ]; then tmux -L $SOCK capture-pane -p -e -t ui; else tmux -L $SOCK capture-pane -p -t ui; fi ;;
stop)
  tmux -L $SOCK kill-server 2>/dev/null
  for pid in $(pgrep -f 'herdr'); do
    if tr '\0' '\n' < /proc/$pid/environ 2>/dev/null | grep -qx "XDG_CONFIG_HOME=$X"; then echo "kill stand pid $pid: $(ps -o args= -p $pid | cut -c1-80)"; kill -TERM $pid; fi
  done ;;
esac
