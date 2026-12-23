import { describe, expect, test } from 'bun:test';
import { renderMarkdown } from '../src/lib/markdown';

describe('roger-action links', () => {
  test('render as action buttons carrying the action and its argument', () => {
    const html = renderMarkdown(
      '> **MCP server "linear" needs authentication:** Its tools are unavailable.\n>\n> [Reconnect](<roger-action:mcp-reconnect:linear>)',
      { cache: false }
    );
    expect(html).toContain(
      '<button type="button" class="md-action-btn" data-md-action="mcp-reconnect" data-md-action-arg="linear">Reconnect</button>'
    );
  });

  test('keep a sign-in URL with a query string intact', () => {
    const html = renderMarkdown(
      '> [Sign in](<roger-action:open-url:https://mcp.linear.app/authorize?client_id=a&state=b>)',
      { cache: false }
    );
    expect(html).toContain(
      'data-md-action="open-url" data-md-action-arg="https://mcp.linear.app/authorize?client_id=a&amp;state=b">Sign in</button>'
    );
  });

  test('still render links saved in transcripts under the old scheme', () => {
    const html = renderMarkdown('[Reconnect](<clankers-action:mcp-reconnect:linear>)', { cache: false });
    expect(html).toContain('data-md-action="mcp-reconnect" data-md-action-arg="linear">Reconnect</button>');
  });
});
