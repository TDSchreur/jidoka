#!/bin/sh
# PreToolUse hook: AGENTS.md says every change goes through a jidoka run, and a run works in its own git worktree.
# Deny edits to files in this repository's main checkout; allow linked worktrees and files outside the repository.
# Works for Claude, Codex and Copilot payloads (see hook-paths.sh).
# Set JIDOKA_ALLOW_MAIN_EDITS=1 when the user explicitly says to work without jidoka.
set -eu

main() {
  [ "${JIDOKA_ALLOW_MAIN_EDITS:-}" = 1 ] && exit 0
  # shellcheck source=hook-paths.sh
  . "$(dirname -- "$0")/hook-paths.sh"
  paths=$(edited_paths "$(cat)")
  while IFS= read -r path; do
    [ -n "$path" ] && check_path "$path"
  done <<EOT
$paths
EOT
  exit 0
}

# Exits 2 when $1 is in the main checkout of a repository that carries this hook.
check_path() {
  path=$1
  # Start from the nearest existing directory, since Write may create new directories.
  dir=$(dirname -- "$path")
  while [ ! -d "$dir" ] && [ "$dir" != "/" ] && [ "$dir" != "." ]; do dir=$(dirname -- "$dir"); done

  git_dir=$(git -C "$dir" rev-parse --path-format=absolute --git-dir 2>/dev/null) || return 0
  common_dir=$(git -C "$dir" rev-parse --path-format=absolute --git-common-dir 2>/dev/null) || return 0
  top=$(git -C "$dir" rev-parse --show-toplevel 2>/dev/null) || return 0

  # Only guard repositories that carry this hook.
  [ -f "$top/.claude/hooks/require-jidoka-run.sh" ] || return 0
  [ "$git_dir" != "$common_dir" ] && return 0

  printf 'Blocked: %s is in the main checkout. Start or continue a jidoka run (the jidoka skill) and edit in its worktree.\n' "$path" >&2
  exit 2
}

main "$@"
