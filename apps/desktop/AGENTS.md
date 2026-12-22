# `desktop-gpui`

Conventions for state and async work in the native desktop app. Commands and CI checks are in the root `AGENTS.md`.

## State and async work

- A GPUI `Task` that serves a piece of state lives in that state's field or enum variant, so replacing or dropping the state cancels the work. Detach only work that must outlive its view.
- Don't detach a `Task<Result<_>>` or drop a fallible call with `let _ =` without logging the error. Log lost audio, lost transcript text or a failed save at `error!`: the local log (`src/telemetry/log.rs`) is the only record of a failure, because Wavesync sends nothing anywhere.
- Log a failure you otherwise drop with `crate::log_err!(result)`, which records the call site. GPUI's `detach_and_log_err` and gpui_util's `log_err` log without a location; inside a task, log with `log_err!` before it ends instead.
- Store what a worker reports and filter by phase or mode when rendering. A projection that drops data while a capture is starting loses it for good.

## Tests

- Wait on a condition or an explicit completion signal, never on a fixed number of sleeps or loop rounds. The database, sync and capture run on tokio threads that `run_until_parked` doesn't drain.
