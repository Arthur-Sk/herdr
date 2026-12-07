#!/usr/bin/env bash
# Install a built herdr onto the running server by live handoff, keeping every pane.
# Usage: scripts/install-live.sh [BIN]   (default: target/release/herdr of this checkout)
# Backups go to ~/.local/state/herdr-install/<stamp>/; the previous binary stays as ~/.local/bin/herdr.prev-<stamp>.
set -euo pipefail

repo=$(cd "$(dirname "$0")/.." && pwd)
bin=${1:-$repo/target/release/herdr}
dest=$HOME/.local/bin/herdr
stamp=$(date +%Y%m%d-%H%M%S)
backup=$HOME/.local/state/herdr-install/$stamp
claude_hook=$HOME/.claude/hooks/herdr-agent-state.sh
claude_settings=$HOME/.claude/settings.json

[ -x "$bin" ] || { echo "no executable $bin" >&2; exit 1; }
mkdir -p "$backup"
cp -a "$HOME/.config/herdr/config.toml" "$backup/config.toml"
[ -f "$claude_hook" ] && cp -a "$claude_hook" "$backup/herdr-agent-state.sh"
cp -a "$claude_settings" "$backup/settings.json"

snapshot() {
	herdr agent list | python3 -I -c '
import json, sys
for a in json.load(sys.stdin)["result"]["agents"]:
    print(a["pane_id"], (a.get("agent_session") or {}).get("value", "-"))' | sort
}
snapshot >"$backup/agents-before.txt"
herdr pane list >"$backup/panes-before.json"

cp -a "$dest" "$dest.prev-$stamp"
install -m755 "$bin" "$dest.new"
mv -f "$dest.new" "$dest"
echo "installed $("$dest" --version 2>/dev/null | head -1); previous kept as $dest.prev-$stamp"

herdr server live-handoff --import-exe "$dest"
sleep 3

snapshot >"$backup/agents-after.txt"
herdr pane list >"$backup/panes-after.json"
python3 -I - "$backup" <<'EOF'
import json, sys
d = sys.argv[1]
def panes(name):
    data = json.load(open(f"{d}/{name}"))
    items = data.get("result", {}).get("panes", [])
    return sorted(p.get("pane_id") for p in items)
before, after = panes("panes-before.json"), panes("panes-after.json")
print(f"panes: {len(before)} before, {len(after)} after" + ("" if before == after else f"; lost {sorted(set(before) - set(after))}"))
EOF
if diff -u "$backup/agents-before.txt" "$backup/agents-after.txt"; then
	echo "agent sessions: unchanged"
else
	echo "agent sessions changed: see the diff above" >&2
fi

herdr integration install claude >/dev/null
herdr integration status | grep '^claude:'
if ! diff -q "$backup/settings.json" "$claude_settings" >/dev/null; then
	echo "settings.json changed by the integration:"
	diff -u "$backup/settings.json" "$claude_settings" | grep '^[+-]' | grep -v '^[+-][+-]' | head -20
fi

command -v agents-channel >/dev/null && agents-channel who | grep -c 'online' | sed 's/^/bus agents online: /'
[ -x "$HOME/agents-kit/agents" ] && "$HOME/agents-kit/agents" labels sync >/dev/null && echo "agent labels synced"
echo "backup: $backup"
