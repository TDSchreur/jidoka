## Fixed

- A subagent that finishes just after a run moves to the next stage is no longer reported there as running on an unrelated model. It is judged in the stage its work started in, and usage rows record that part as `carried_over` (#810).
