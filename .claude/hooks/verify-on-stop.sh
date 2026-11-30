#!/bin/sh
# Stop hook: when Rust or dashboard files changed, run `scripts/verify.sh --quick` and show failures to the user.
# On failure Claude and Codex get exit 1 (a non-blocking error shown to the user). Copilot ignores exit 1 and shows
# stderr only on exit 2, so a payload with "stop_reason" (Copilot only) gets exit 2.
# Skips the run the agent triggers when it continues because of a Stop hook. Set JIDOKA_SKIP_STOP_VERIFY=1 to turn it off.
set -u

main() {
  [ "${JIDOKA_SKIP_STOP_VERIFY:-}" = 1 ] && exit 0
  # shellcheck source=hook-paths.sh
  . "$(dirname -- "$0")/hook-paths.sh"
  input=$(cat)
  case "$input" in *'"stop_hook_active":true'* | *'"stop_hook_active": true'*) exit 0 ;; esac

  project=${CLAUDE_PROJECT_DIR:-$(payload_cwd "$input")}
  cd -- "${project:-.}" || exit 0
  # The payload cwd can be a subdirectory, and Codex sets no CLAUDE_PROJECT_DIR.
  top=$(git rev-parse --show-toplevel 2>/dev/null) && { cd -- "$top" || exit 0; }
  [ -x scripts/verify.sh ] || exit 0
  changed=$(git status --porcelain 2>/dev/null | cut -c4-) || exit 0
  printf '%s\n' "$changed" | grep -Eq '(\.rs|^Cargo\.(toml|lock)|^build\.rs|^dashboard/|^tests/dashboard.*\.py)$|^(src|dashboard)/' || exit 0

  out=$(scripts/verify.sh --quick 2>&1) && exit 0
  printf 'scripts/verify.sh --quick failed:\n%s\n' "$(printf '%s\n' "$out" | tail -n 40)" >&2
  case "$input" in *'"stop_reason"'*) exit 2 ;; esac
  exit 1
}

main "$@"
