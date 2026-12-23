---
name: slack
description: List Slack channels and DMs, read channel, DM or thread history, and post messages via Roger's built-in `roger-integrations` MCP server.
---

# Slack Integration (`roger-integrations` MCP)

Use the built-in **`roger-integrations`** MCP server (`/mcp/integrations`, injected automatically into every session) to interact with Slack. It uses the owner's user token (`xoxp-`), so you read and post as them. Authentication is handled automatically via scoped session token—never look for, inspect or request Slack tokens.

## Tools

- **`slack_channels`**: List the owner's channels, DMs and group DMs (`{}`). Each has a `kind`.
- **`slack_history`**: Read recent messages from a conversation or replies in a thread with `{ "channel": "C12345" | "#engineering", "thread_ts"?: "<ts>", "limit"?: 50 }`.
- **`slack_post`** *(mutating — requires UI approval)*: Post a message or thread reply with `{ "channel": "C12345" | "#engineering", "text": "<message>", "thread_ts"?: "<ts>" }`.

Pass `channel` as an ID or `#name`. People's names are not accepted; for a DM, find its ID with `slack_channels`. Authors and mentions come back as names.

## Reading DMs

The first DM or group DM read in a chat pauses while the user is asked to allow it. Approval covers all their DMs and group DMs for this chat. Wait for the tool call to return, and if it is rejected, do not retry; tell the user.

## Approval Gate

`slack_post` is a mutating action that always needs approval. The user can edit the text but not where it goes. It pauses while Roger prompts the user to **Approve**, **Edit**, or **Reject** the message in the UI:
- Wait for the tool call to return (do not cancel prematurely).
- If approved (or edited), check the returned JSON (`approved`, `edited`, `channel`, and final `message` payload).
- If rejected, the tool returns an error with the rejection reason—respect the rejection and inform the user.
