---
name: study-notes
description: Adjust subtitle size or save a frame on request in OpenPlayer.
---

Use the enabled `example.study.notes` package through `plugin_call` only when asked.

- `resize-text` takes a numeric `scale`, for example `{"scale":1.25}`.
- `remember` takes an optional `subtitles` boolean. The host chooses the destination.

Confirm success only after the host returns a successful result. A cancelled request has no result.
