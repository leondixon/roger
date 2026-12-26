---
name: linear
description: Read, search, comment on, and update Linear issues via Roger's built-in `roger-integrations` MCP server.
---

# Linear Integration (`roger-integrations` MCP)

Use the built-in **`roger-integrations`** MCP server (`/mcp/integrations`, injected automatically into every session) to interact with Linear. Authentication is handled automatically via scoped session token—never inspect or request `LINEAR_API_KEY`.

## Tools

- **`linear_list`**: List issues with optional `{ "query": "<search>", "status": "<workflow state>" }`.
- **`linear_get`**: Fetch full issue details and comments with `{ "issue_id": "ENG-123" }`.
- **`linear_comment`** *(mutating — requires UI approval)*: Add a markdown comment with `{ "issue_id": "ENG-123", "body": "<markdown>" }`.
- **`linear_update`** *(mutating — requires UI approval)*: Update fields on an issue with `{ "issue_id": "ENG-123", "title"?: "...", "status"?: "...", "priority"?: "High" | 1..4, "description"?: "..." }` (at least one mutable field required).

## Approval Gate

Mutating tools (`linear_comment`, `linear_update`) pause while Roger prompts the user to **Approve**, **Edit**, or **Reject** the action in the UI:
- Wait for the tool call to return (do not cancel prematurely).
- If approved (or edited), inspect the returned JSON (`approved`, `edited`, and the final applied comment/issue payload).
- If rejected, the tool returns an error with the rejection reason—respect the rejection and inform the user.
