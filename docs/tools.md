# Tools

A tool that changes something asks before it runs, unless the current [mode](app-and-terminal.md#modes) allows it. Plan mode offers only read-only tools. Any tool can be switched off, and tools that cannot work are not offered.

## Files and shell

Letronna reads, searches, writes and edits files, and shows a diff before each change. It also runs shell commands, and long-running ones move to the background (`/jobs`). If a [language server](extending.md#language-servers) is configured, errors an edit introduces reach the model on its next step.

## Web search

The **Web** toggle uses the gateway's own search, where there is one. A search service works with any gateway; set one up under Settings › Search or with `/search services`:

| Service | Needs |
|---|---|
| Brave, Tavily, Exa | An API key |
| SearXNG | Your own server, with `json` in its `formats` |
| DuckDuckGo | Nothing. Unofficial and may be rate-limited. |

With none chosen, `search_web` searches through the gateway where it sells search, such as Letronna's or a gateway whose model list has search models, and falls back to DuckDuckGo in the same search when the gateway cannot answer. The approval card says who pays.

Letronna's search comes in three settings, under Settings › Search or with `/search letronna auto|free|paid`:
- **Auto** (the default) tries its free search first, and uses the paid one, from your credit, only when the free one finds nothing.
- **Free** uses its free search alone, with no credit used.
- **Paid** uses the paid search alone, which gives the steadiest results. A chosen service is the only one used: choose DuckDuckGo alone (Use alone in Settings › Search, or `/search services`) to keep every search off the gateway's paid search.

## Browser

`browse` reads pages, takes screenshots and reads the console. `use_page` clicks, types and runs scripts. By default both drive the Chrome, Edge or Brave already installed, over the DevTools protocol, so nothing is downloaded.

- **What the model sees**: the page's accessibility tree, with refs such as `e12` to act on.
- **Profiles**: each session gets its own private browser. Settings › Privacy can switch this to one shared, persistent profile.
- **In the window**: the browser shows live beside the chat, and you can use it too. Sign in, get past a check, or point at an element to comment on it.
- **A page handed to you**: for what only you can do on a page, a password, a code sent to you or a check that you are human, the model does not ask for your password and types none. It hands the page over (`browse`'s `hand_over`) and waits, with a card that says what to do. You do it on the page, in the window beside the chat, the browser's own window, or from the Letronna app when the run is in Letronna Cloud, and answer the card when you are done. It is asked in every mode, and no "yes for all" covers it. With nobody there, or no way for you to reach the page, the model is told so and says what was left undone.
- **Remote browsers**: a remote Chrome or a cloud browser also works; see `LETRONNA_BROWSER_URL` in [Configuration](configuration.md).
- **Safety**: an address carrying one of your keys is never opened, and neither is a cloud metadata service.

### Experimental Safari backend

On macOS, enable the Develop menu in Safari Settings › Advanced, then choose Develop › Allow Remote Automation. Start Letronna with `LETRONNA_BROWSER=safari` to opt in. It starts the local `safaridriver`; this backend does not have Chromium parity.

Safari supports `browse` open, look, back and viewport or full-page screenshots, and `use_page` eval, clicks and typing by ref. Open a page first and use the latest listing's refs. Look lists visible interactive elements in frames, up to 32 frames total, eight levels deep, 32 children per frame and 100 elements per frame. Frame origins are listed: ref actions in cross-origin frames require `frame` to match the listed origin; eval cannot select a frame. Typing clears the field first; `submit` and the `keys` option are not supported. The `press` action, point clicks and other browser actions are not supported. The browser panel shows a periodically refreshed, read-only Safari preview; interact in Safari's own window.

Full-page screenshots stitch viewport captures and restore the original scroll position; fixed or sticky elements may repeat, and changing content may cause artifacts. They fail rather than return a partial image if capture or scroll restoration fails. Limits are 4,096 × 16,384 image pixels, 128 tiles, 64 MiB combined output and one decoded tile, and 3.5 MiB for the encoded PNG. Geometry must be in whole CSS pixels, with no zoom or non-overlay scrollbars; the device pixel ratio must be a stable integer from 1 to 4. Safari may save downloads to its normal Downloads location; Letronna does not move or rename them.

Only one Safari session is held at a time in a Letronna process, and it is not shared between conversations. The local driver uses an unauthenticated loopback endpoint and trusts local processes: another local process could impersonate it during startup. Use it only on a machine whose local processes you trust.

For a light headless browser on macOS and Linux, add [Lightpanda](https://github.com/lightpanda-io/browser) as an MCP server:

```json
{
  "mcpServers": {
    "lightpanda": {
      "command": "lightpanda",
      "args": ["mcp"],
      "env": { "LIGHTPANDA_DISABLE_TELEMETRY": "true" }
    }
  }
}
```

## Images, speech and video

These tools run on Letronna's hosted models whatever gateway the chat uses. They are paid from your credit, so they ask first.

A ChatGPT plan makes pictures too. In a chat signed in with ChatGPT, `make_image` and `edit_image` use the plan, which covers them and counts them toward its image limit; they still ask first. The plan's model picks the size itself, and its edits take up to 5 pictures and no mask. With a Letronna account as well, picking a hosted image model with `/model image` has `make_image` use that one instead, paid from your credit; `edit_image` stays on the chat's gateway. Without an account, a ChatGPT sign-in is enough for `make_image` in any chat. Speech, transcription and video need the account.

| Tool | Makes | Billed per |
|---|---|---|
| `make_image` | An image from a description | Image |
| `edit_image` | Edits to existing images, with an optional mask; uses the chat's own gateway | Image |
| `speak` | Speech from text | Character |
| `transcribe` | Text from audio or video, up to 25 MB | Minute |
| `make_video` | A short MP4 | Second |

Output is saved to `media/` in the project. `/model image|speech|video` picks a model for each; otherwise the cheapest working one is used.

## Computer use

On macOS, and on Linux under X11, the agent can operate desktop apps. It asks once for each app.

## Helpers and workflows

- **Helpers** are sub-agents. They:
  - work side by side and share the session's task list
  - can be forked from the conversation, and can wait idle for more work
  - can each work in their own git worktree
  - share one token budget across the whole tree
  - can be watched, steered and stopped
- **Workflows** are sandboxed JavaScript scripts that run many agents. Letronna can write one and run it once you approve it. `@crew` opts a single message into orchestration.

## Memory

`USER.md` holds what Letronna knows about you, and `MEMORY.md` holds its own notes. Both are kept in the data folder by the `memory` tool, and you can edit them. Each project also gets a memory of its own, which refuses keys and planted instructions.
