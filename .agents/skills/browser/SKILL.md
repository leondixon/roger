---
name: browser
description: Capture browser page screenshots and attach them to the active Roger chat via Roger's built-in `roger-integrations` MCP server.
---

# Browser Capture (`roger-integrations` MCP)

Use the built-in **`roger-integrations`** MCP server (`/mcp/integrations`, injected automatically into every session) to capture webpage screenshots or ingest local screenshot files into Roger so they render inline in the chat UI.

## Tool

- **`browser_capture`**: Capture a URL (or ingest a local image file) and attach it to the active chat:
  ```json
  {
    "url": "http://localhost:4000",
    "title": "Optional descriptive title",
    "source_path": "/optional/path/to/local.png",
    "chat_id": "<optional chat ID>"
  }
  ```

## Roger's own UI

Do not point `browser_capture` at Roger or open Electron. Start Roger Test, a hidden copy with demo data, take a screenshot and attach it:

```bash
bun run dev --test
bun run dev --test shot   # prints the PNG path
bun run dev --test stop
```

Pass the printed path as `source_path`. The `verify` skill covers inspecting and driving the page.

## Notes

- `chat_id` defaults automatically to the caller's active chat via the scoped session token.
- Pass `source_path` if you already captured a PNG/image locally and want Roger to store and display it for `url` instead of launching a headless browser.
- A failed capture, or a `source_path` that is not an existing file, returns an error and attaches nothing.
- Authentication is handled automatically over Roger's stateless local HTTP MCP endpoint.
