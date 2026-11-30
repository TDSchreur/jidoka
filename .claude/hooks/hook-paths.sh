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

# Prints every edited path in the payload in $1, absolute when the payload has a cwd.
edited_paths() {
  cwd=$(payload_cwd "$1")
  {
    printf '%s' "$1" | grep -Eo "\"(file_path|notebook_path|path)\"[[:space:]]*:[[:space:]]*\"$json_string\"" |
      sed -e 's/^"[a-z_]*"[[:space:]]*:[[:space:]]*"//' -e 's/"$//'
    # In the JSON string a patch line ends at the escaped newline, a two character backslash n.
    printf '%s' "$1" | grep -Eo "\*\*\* (Add File|Update File|Delete File|Move to): ([^\"\\\\]|\\\\\\\\)*" |
      sed 's/^\*\*\* [A-Za-z ]*: //'
  } | sed 's|\\\\|/|g' | while IFS= read -r edited; do
    case "$edited" in
      /* | [A-Za-z]:/*) printf '%s\n' "$edited" ;;
      *) if [ -n "$cwd" ]; then printf '%s/%s\n' "$cwd" "$edited"; else printf '%s\n' "$edited"; fi ;;
    esac
  done
}
