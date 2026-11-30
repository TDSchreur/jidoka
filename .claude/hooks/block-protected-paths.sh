#!/bin/sh
# PreToolUse hook: deny hand edits to generated or vendored paths: target/, third-party/ and Cargo.lock at the repository root.
# Cargo owns Cargo.lock and target/; third-party/ is vendored. Set JIDOKA_ALLOW_PROTECTED_EDITS=1 when an edit is intended.
# Works for Claude, Codex and Copilot payloads (see hook-paths.sh).
set -eu

main() {
  [ "${JIDOKA_ALLOW_PROTECTED_EDITS:-}" = 1 ] && exit 0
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

# Exits 2 when $1 is a protected path of a repository that carries this hook.
check_path() {
  path=$1
  # Start from the nearest existing directory, since Write may create new directories; $rest is what is below it.
  dir=$(dirname -- "$path")
  rest=$(basename -- "$path")
  while [ ! -d "$dir" ] && [ "$dir" != "/" ] && [ "$dir" != "." ]; do
    rest=$(basename -- "$dir")/$rest
    dir=$(dirname -- "$dir")
  done
  top=$(git -C "$dir" rev-parse --show-toplevel 2>/dev/null) || return 0

  # Only guard repositories that carry this hook.
  [ -f "$top/.claude/hooks/block-protected-paths.sh" ] || return 0

  # git resolves "." and ".." in $dir, so the path is compared relative to the repository top.
  rel=$(git -C "$dir" rev-parse --show-prefix)$rest
  case "$rel" in
    target/* | third-party/* | Cargo.lock)
      deny "Blocked: $path is generated or vendored. Let cargo update Cargo.lock and target/; change third-party/ by re-vendoring. Set JIDOKA_ALLOW_PROTECTED_EDITS=1 if this edit is intended."
      ;;
  esac
}

main "$@"
