# Local OpenPlayer plans

The desktop owns tool discovery, authorization, media scope and dispatch. The engine persists confirmed schedules, named playlists and checkpoints in the active profile. The MCP `automation` tool accepts an `action` and an `args` object. A remote save requires review in the player. Turn on OS launch separately in the player when needed.

## Preview a four-channel workflow

Use `plugin_list` to check the installed providers and confirm the playlist is configured in IPTV. Replace the channel names with names from that playlist. Preview the plan, review the same arguments with action `save`, then run the confirmed manual plan using `{"action":"run","args":{"name":"Morning wall"}}`.

~~~json
{
  "action": "preview",
  "args": {
    "name": "Morning wall",
    "schedule": {"kind": "manual"},
    "steps": [
      {
        "tool": "capability_call",
        "arguments": {
          "capability": "iptv.search-many",
          "input": {"queries": ["News", "Sports", "Music", "Weather"]}
        },
        "timeoutSeconds": 30
      },
      {
        "tool": "capability_call",
        "arguments": {
          "capability": "wall.open",
          "input": {"streams": {"$step": 0, "path": "/streams"}, "audioIndex": 0}
        }
      },
      {
        "tool": "player_state",
        "arguments": {},
        "when": {"step": 1, "path": "/ok", "equals": true}
      }
    ]
  }
}
~~~

References and conditions use a zero-based earlier step and a JSON pointer into its output. A missing result stops the plan. A false condition skips the step. The last step above inspects the main player after a successful wall action. Stream references belong to the current desktop session. On resume after a restart, the desktop can refresh a saved IPTV search if the same channels are still available with unchanged sources. If a channel has changed, stop and review the playlist before proceeding.

## Schedule and recovery

- `manual` waits for a run command. `once` takes `atMs` in Unix milliseconds. `sleep` delays the first step by `seconds`. `interval` takes the same delay before the first run and after each successful run. `episodes` waits for `count` episode completions.
- A step with tool `assistant` waits for an external result. Query `waiting` with the plan name and submit `provide` with its name and `output`. Only share content the user has authorized. Local steps can run without a connected assistant.
- Use `list` to inspect status without reading saved paths or outputs. Use `cancel` to stop further dispatch. A definitive failure can be resumed at that step. If a request timed out or the player stopped before receiving a result, check the actual destination or device before resolving it in the player. An uncertain effect is never retried automatically.
- OS launch is optional for a future one-time plan. It requests a launch of the current player executable for the current user. It does not wake a suspended computer. Windows uses Task Scheduler with an interactive token. Linux requires a running systemd user session and uses a transient timer. macOS requires an installed app bundle and uses a user LaunchAgent at minute precision. Cancelling or deleting a registered plan removes its job. Install paths and OS scheduler availability must be checked on each target platform.
- Use `playlist.save` with `name` and ordered local `items`. `playlist.get`, `playlist.play` and `playlist.delete` take the playlist name. Playback is subject to the current folder permissions.
