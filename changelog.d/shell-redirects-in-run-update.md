## Fixed

- Usage attribution no longer counts a worker-only `jidoka run update` as driving the run when the command ends in a shell redirect such as `2>&1`, `> /dev/null` or `2>/dev/null`; the redirect words are ignored before the update is classified, so a Rework fixer's usage stays out of the Coordinator column (#796).
