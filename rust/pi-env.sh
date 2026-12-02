#!/usr/bin/env bash
# Runs a command (app record / app replay) with pi isolated from the real user setup:
# a fresh HOME, an agent dir relative to each case's own folder (so cases share no state), no inherited
# env (so no API keys), offline, every outbound connection refused (dead proxy and npm registry),
# self-update disabled,
# and the scripted fake model server (rust/fake-provider.mjs) on 127.0.0.1:47811.
# Usage: rust/pi-env.sh rust-anything app record . -- node packages/coding-agent/dist/cli.js
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
home="$root/rust/.pi-home"
# One run at a time: runs share the fake server's port and $home. A lock whose owner died is taken over.
lock="$root/rust/.pi-env.lock"
until mkdir "$lock" 2>/dev/null; do
	owner="$(cat "$lock/pid" 2>/dev/null || true)"
	if [ -n "$owner" ] && ! kill -0 "$owner" 2>/dev/null; then rm -rf "$lock"; continue; fi
	sleep 1
done
echo $$ > "$lock/pid"
fake=""
trap '{ [ -n "$fake" ] && kill $fake && wait $fake; } 2>/dev/null || true; rm -rf "$lock"' EXIT
rm -rf "$home"
mkdir -p "$home/.pi/agent"
FAKE_PROVIDER_DUMP="$home/requests" node "$root/rust/fake-provider.mjs" &
fake=$!
for _ in $(seq 50); do nc -z 127.0.0.1 47811 2>/dev/null && break; sleep 0.1; done
env -i \
	PATH="$PATH" \
	HOME="$home" \
	RUSTUP_HOME="${RUSTUP_HOME:-$HOME/.rustup}" \
	CARGO_HOME="${CARGO_HOME:-$HOME/.cargo}" \
	LANG=C.UTF-8 \
	TERM=dumb \
	TZ=UTC \
	NO_PROXY=127.0.0.1,localhost,crates.io,index.crates.io,static.crates.io \
	no_proxy=127.0.0.1,localhost,crates.io,index.crates.io,static.crates.io \
	PI_CODING_AGENT_DIR=.pi-agent \
	HTTP_PROXY=http://127.0.0.1:9 \
	HTTPS_PROXY=http://127.0.0.1:9 \
	http_proxy=http://127.0.0.1:9 \
	https_proxy=http://127.0.0.1:9 \
	npm_config_registry=http://127.0.0.1:9/ \
	PI_OFFLINE=1 \
	PI_SKIP_VERSION_CHECK=1 \
	PI_SELF_UPDATE_COMMAND="echo pi-self-update-disabled" \
	"$@"
