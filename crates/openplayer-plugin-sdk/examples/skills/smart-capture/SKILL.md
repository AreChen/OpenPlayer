---
name: smart-capture
description: Save the current playback frame with the example Smart capture plugin.
---

Use the installed plugin's `capture` tool only when the user requests a screenshot and grants capture access. Pass an empty object `{}`. Wait for completion before reporting success. A successful example result is `{"saved":true}`. If the user cancels, leave the media untouched and do not retry.
