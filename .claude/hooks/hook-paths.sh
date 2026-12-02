#!/bin/sh
# Sourced by the hooks, never run on its own.
# Claude, Codex and Copilot send different tool payloads; this prints the files an edit touches, one per line:
#   Claude:  "file_path" or "notebook_path"
#   Copilot: "path" for edit and create
#   Codex and Copilot apply_patch: "*** Add File:", "*** Update File:", "*** Delete File:" and "*** Move to:" lines in a patch
# Relative paths are resolved against the payload "cwd" and backslashes become "/". No jq needed.

# A JSON string value: any characters except a quote or backslash, or an escaped pair.
json_string='([^"\\]|\\.)*'

# Prints the first "cwd" value of the payload in $1.
payload_cwd() {
  printf '%s' "$1" | grep -Eo "\"cwd\"[[:space:]]*:[[:space:]]*\"$json_string\"" | head -n 1 |
    sed -e 's/^"cwd"[[:space:]]*:[[:space:]]*"//' -e 's/"$//' -e 's|\\\\|/|g'
}

# Prints the paths of the patch headers in the payload in $1. Only payloads with a patch are scanned, and only a header
# right after an escaped newline (the two characters backslash n in the JSON) counts: patch content lines start with
# "+", "-", a space or "@@", so edit content that merely mentions a header is not read as an edited path.
patch_paths() {
  case "$1" in *'*** Begin Patch'*) ;; *) return 0 ;; esac
  printf '%s' "$1" | grep -Eo "\\\\n\*\*\* (Add File|Update File|Delete File|Move to): ([^\"\\\\]|\\\\\\\\)*" |
    sed 's/^\\n\*\*\* [A-Za-z ]*: //'
}

# Prints every edited path in the payload in $1, absolute when the payload has a cwd.
edited_paths() {
  cwd=$(payload_cwd "$1")
  {
    printf '%s' "$1" | grep -Eo "\"(file_path|notebook_path|path)\"[[:space:]]*:[[:space:]]*\"$json_string\"" |
      sed -e 's/^"[a-z_]*"[[:space:]]*:[[:space:]]*"//' -e 's/"$//'
    patch_paths "$1"
  } | sed 's|\\\\|/|g' | while IFS= read -r edited; do
    case "$edited" in
      /* | [A-Za-z]:/*) printf '%s\n' "$edited" ;;
      *) if [ -n "$cwd" ]; then printf '%s/%s\n' "$cwd" "$edited"; else printf '%s\n' "$edited"; fi ;;
    esac
  done
}

# Denies the tool call with the reason in $1 and exits 2. Claude and Codex read the reason from stderr;
# Copilot shows the agent only the permissionDecisionReason on stdout.
deny() {
  printf '%s\n' "$1" >&2
  reason=$(printf '%s' "$1" | sed -e 's/\\/\\\\/g' -e 's/"/\\"/g')
  printf '{"permissionDecision":"deny","permissionDecisionReason":"%s"}\n' "$reason"
  exit 2
}
