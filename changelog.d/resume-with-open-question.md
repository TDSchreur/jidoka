## Fixed

- `jidoka run resume` now holds while a user-input question is still open in the agent log: the next log collection no longer blocks the run again for that question, only for a newer one (#807).
