---
name: jidoka-grill-with-docs
description: User-invoked interview that sharpens a plan or design and also records glossary terms and ADRs as decisions land. Use jidoka-grilling instead to grill without writing docs.
disable-model-invocation: true
---

Call the Skill tool twice, for "jidoka-grilling" and "jidoka-domain-modeling".

Ask about a breaking change only when the request implies one: it renames, removes or changes a route, flag, field, format or other public contract. Make it one question in the round, with your recommended answer, usually to keep the old contract working. Record the answer in the spec's Compatibility section: an approved break with what callers must do, or "Breaking changes: none". When the request implies no break, do not ask; the spec says "Breaking changes: none".
