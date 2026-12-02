# Full Build verifies tickets before completion

Full Build requires the latest passing `tickets-verified` result with a commit for the ticket's current attempt before a CLI or API update can mark it done. Checking at completion surfaces skipped verification while the ticket can still be active, and Build exit checks that the verified commit belongs to the candidate's history. Existing done tickets keep their status so older runs can continue reporting progress and reopen tickets that need verification.
