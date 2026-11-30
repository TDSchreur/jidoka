#!/bin/sh
# PostToolUse hook: format the edited Rust files so `cargo fmt --check` does not fail later.
# Never blocks the edit: a file that does not parse is left for the compiler to report.
set -u

main() {
  # shellcheck source=hook-paths.sh
  . "$(dirname -- "$0")/hook-paths.sh"
  command -v rustfmt >/dev/null 2>&1 || exit 0
  paths=$(edited_paths "$(cat)")
  while IFS= read -r path; do
    case "$path" in
      *.rs) [ -f "$path" ] && { rustfmt --edition 2024 -- "$path" >/dev/null 2>&1 || true; } ;;
    esac
  done <<EOT
$paths
EOT
  exit 0
}

main "$@"
