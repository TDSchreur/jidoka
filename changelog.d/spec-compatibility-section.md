## Added

- Specs written by `jidoka-to-spec` have a Compatibility section that lists the public contracts the change touches and ends with "Breaking changes: none" or the breaks the user approved, with what callers must do.
- The glossary defines Public contract, Breaking change and Approved break.

## Changed

- Balanced and Fast acceptance criteria include one compatibility line: "No public contract changes" or the approved breaks.
- `jidoka-grill-with-docs` asks about a breaking change only when the request implies one, and records the answer in the spec's Compatibility section.
