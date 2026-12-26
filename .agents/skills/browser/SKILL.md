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
    "url": "http://localhost:3000",
    "title": "Optional descriptive title",
    "source_path": "/optional/path/to/local.png",
    "chat_id": "<optional chat ID>"
  }
  ```

## Roger's own UI

Do not point `browser_capture` at Roger or open its window. Draw a screenshot off screen from demo data and attach it:

```bash
cargo run -p roger-app -- --size 1280x820 test shot <scratch folder>/roger.png
```

Pass the file's absolute path as `source_path`. `url` is still required but is only a label then, so use `roger-app://test`. The `verify` skill covers inspecting and driving the UI.

## Notes

- `chat_id` defaults automatically to the caller's active chat via the scoped session token.
- Pass `source_path` if you already captured a PNG/image locally and want Roger to store and display it for `url` instead of launching a headless browser.
- A failed capture, or a `source_path` that is not an existing file, returns an error and attaches nothing.
- Authentication is handled automatically over Roger's stateless local HTTP MCP endpoint.
