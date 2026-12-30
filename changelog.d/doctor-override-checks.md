## Fixed

- `jidoka doctor`'s `overrides` check now warns for Codex when a custom agent named `default`, `worker` or `explorer` sets `model` or `model_reasoning_effort`, instead of skipping. For Copilot CLI it warns only for a subagent with `modelPolicy: "required"`; a `model` or `effortLevel` alone no longer warns, because the value passed for the subagent wins (#819).
