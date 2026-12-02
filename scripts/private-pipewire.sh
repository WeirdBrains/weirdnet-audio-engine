#!/usr/bin/env bash
# Runs a command against a PRIVATE PipeWire and WirePlumber whose only output is a null sink, so nothing ever reaches the real speakers,
# and the real PipeWire session is never touched (everything runs under `env -i` with its own XDG_RUNTIME_DIR).
#
#   scripts/private-pipewire.sh cargo test --features cpal -- --ignored --nocapture
#
# The command inherits only: PATH, HOME (private), XDG_RUNTIME_DIR, XDG_CONFIG_HOME, XDG_STATE_HOME, XDG_CACHE_HOME, WEIRDNET_PRIVATE_AUDIO=1, and CARGO_TARGET_DIR /
# CARGO_HOME / RUSTUP_HOME if they were set. No DISPLAY, WAYLAND_DISPLAY, DBUS_SESSION_BUS_ADDRESS or PULSE_SERVER.
set -euo pipefail

[ "$#" -gt 0 ] || { echo "usage: $0 command [args...]" >&2; exit 2; }
for bin in pipewire wireplumber pw-cli; do command -v "$bin" >/dev/null || { echo "missing $bin" >&2; exit 2; }; done

root="$(mktemp -d /tmp/weirdnet-pw.XXXXXX)"
mkdir -p "$root/run" "$root/home" "$root/config/pipewire/pipewire.conf.d" "$root/config/wireplumber/wireplumber.conf.d" "$root/state" "$root/cache" "$root/log"
chmod 700 "$root/run"

cat > "$root/config/pipewire/pipewire.conf.d/10-null-sink.conf" <<'EOF'
context.objects = [
    { factory = adapter
      args = {
          factory.name     = support.null-audio-sink
          node.name        = weirdnet-null
          node.description = "Weirdnet test sink (discards audio)"
          media.class      = Audio/Sink
          audio.position   = [ FL FR ]
          object.linger    = true
      }
    }
]
EOF

# WirePlumber with no hardware: only the policy that links streams to the default sink.
cat > "$root/config/wireplumber/wireplumber.conf.d/10-no-hardware.conf" <<'EOF'
wireplumber.profiles = {
  main = {
    hardware.audio = disabled
    hardware.bluetooth = disabled
    hardware.video-capture = disabled
  }
}
EOF

envvars=(
    "PATH=$PATH"
    "HOME=$root/home"
    "XDG_RUNTIME_DIR=$root/run"
    "XDG_CONFIG_HOME=$root/config"
    "XDG_STATE_HOME=$root/state"
    "XDG_CACHE_HOME=$root/cache"
    "WEIRDNET_PRIVATE_AUDIO=1"
)
# HOME is private, so cargo and rustup must be told where the real ones are.
envvars+=("CARGO_HOME=${CARGO_HOME:-$HOME/.cargo}" "RUSTUP_HOME=${RUSTUP_HOME:-$HOME/.rustup}")
[ -z "${CARGO_TARGET_DIR-}" ] || envvars+=("CARGO_TARGET_DIR=$CARGO_TARGET_DIR")

pids=()
cleanup() {
    for p in "${pids[@]:-}"; do [ -n "$p" ] && kill "$p" 2>/dev/null || true; done
    sleep 0.3
    # Only ever removes the directory this script created.
    case "$root" in /tmp/weirdnet-pw.??????) rm -rf "$root" ;; esac
}
trap cleanup EXIT

env -i "${envvars[@]}" pipewire >"$root/log/pipewire.log" 2>&1 &
pids+=("$!")
for _ in $(seq 1 50); do
    [ -S "$root/run/pipewire-0" ] && break
    sleep 0.1
done
[ -S "$root/run/pipewire-0" ] || { echo "private pipewire did not start:"; cat "$root/log/pipewire.log"; exit 1; }

env -i "${envvars[@]}" wireplumber >"$root/log/wireplumber.log" 2>&1 &
pids+=("$!")

# Wait until the null sink is the default and a session manager is running.
ready=""
for _ in $(seq 1 100); do
    if env -i "${envvars[@]}" pw-cli ls Node 2>/dev/null | grep -q 'weirdnet-null' && env -i "${envvars[@]}" pw-metadata -n default 2>/dev/null | grep -q 'default.audio.sink'; then
        ready=1
        break
    fi
    sleep 0.1
done
[ -n "$ready" ] || { echo "private session did not become ready"; cat "$root/log/wireplumber.log"; exit 1; }
echo "private PipeWire ready in $root (only node: weirdnet-null)" >&2

set +e
env -i "${envvars[@]}" "$@"
status=$?
set -e
exit "$status"
