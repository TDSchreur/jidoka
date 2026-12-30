#!/bin/sh
# Run a command against this checkout's jidoka without touching the real run data.
# It builds the checkout, makes a temporary home, data folder and git repository, starts a dashboard there and runs
# the command in that repository with the built jidoka first on PATH. The dashboard and the folder are removed
# afterwards, and the script exits with the command's status. Stdout holds only the command's output.
# Usage: scripts/try-local.sh <command> [args...]
set -eu

# How often and how long to look for the dashboard's discovery file: 300 looks of 0.1 s, at least 30 s.
READY_ATTEMPTS=300
READY_INTERVAL=0.1

work=''
dashboard=''

fail() {
  printf '%s\n' "$*" >&2
  exit 1
}

# Stops the dashboard before removing the folder (Windows locks open files) and keeps the exit status.
cleanup() {
  status=$?
  if [ -n "$dashboard" ]; then
    # Both fail when the dashboard already stopped, which is fine.
    kill "$dashboard" 2>/dev/null || :
    wait "$dashboard" 2>/dev/null || :
  fi
  if [ -n "$work" ]; then
    rm -rf -- "$work" || printf 'Could not remove %s\n' "$work" >&2
  fi
  exit "$status"
}

# Points every home, config and data location inside $1 and clears the variables that name an agent or a session.
# Keep in sync with isolate in tests/common/mod.rs.
isolate() {
  export HOME="$1" USERPROFILE="$1"
  export XDG_CONFIG_HOME="$1/config" APPDATA="$1/config"
  export XDG_DATA_HOME="$1/data" LOCALAPPDATA="$1/data"
  export CLAUDE_CONFIG_DIR="$1/.claude" CODEX_HOME="$1/.codex" COPILOT_HOME="$1/.copilot"
  unset JIDOKA_AGENT JIDOKA_TEST_ADDRESS
  unset CLAUDE_CODE_SESSION_ID CODEX_SESSION_ID CODEX_THREAD_ID COPILOT_AGENT_SESSION_ID
}

# Starts the dashboard in the background and waits until the CLI can find it.
start_dashboard() {
  "$1" dashboard --no-usage </dev/null >"$work/dashboard.log" 2>&1 &
  dashboard=$!
  attempts=0
  until [ -s "$work/home/data/jidoka/dashboard.json" ]; do
    attempts=$((attempts + 1))
    if ! kill -0 "$dashboard" 2>/dev/null || [ "$attempts" -gt "$READY_ATTEMPTS" ]; then
      cat "$work/dashboard.log" >&2
      fail 'The dashboard did not start; its output is above.'
    fi
    sleep "$READY_INTERVAL"
  done
}

main() {
  if [ "$#" -eq 0 ]; then
    printf 'usage: try-local.sh <command> [args...]\n' >&2
    exit 2
  fi
  command -v cargo >/dev/null 2>&1 || fail 'cargo is not available. Install the Rust toolchain from https://rustup.rs'
  command -v git >/dev/null 2>&1 || fail 'git is not available. Install git.'
  case "$0" in
    */*) root="${0%/*}/.." ;;
    *) root=.. ;;
  esac
  # Built in a subshell so the command keeps the caller's arguments, and before HOME changes: cargo and rustup use it.
  # The path is made absolute because the command runs elsewhere and CARGO_TARGET_DIR may be relative.
  bin=$(
    cd -- "$root" &&
      cargo build --locked --quiet >&2 &&
      cd -- "${CARGO_TARGET_DIR:-target}/debug" &&
      pwd
  ) || fail 'The build failed, so nothing was run.'

  trap cleanup EXIT
  trap 'exit 129' HUP
  trap 'exit 130' INT
  trap 'exit 143' TERM
  work=$(mktemp -d)
  mkdir "$work/home" "$work/repository"
  isolate "$work/home"
  cd -- "$work/repository"
  git init --quiet
  git -c user.name=try-local -c user.email=try-local@example.invalid -c commit.gpgsign=false \
    commit --quiet --allow-empty -m 'Initial commit'
  start_dashboard "$bin/jidoka"

  PATH="$bin:$PATH"
  export PATH
  "$@"
}
main "$@"
