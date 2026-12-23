import { describe, expect, test } from 'bun:test';
import { requestOriginLabel } from '../src/lib/requestOrigin';

describe('requestOriginLabel', () => {
  test('names Roger for the launcher chat and for a request with no chat', () => {
    expect(requestOriginLabel('chat-launcher', 'chat-launcher')).toBe('Roger');
    expect(requestOriginLabel(null, 'chat-launcher')).toBe('Roger');
  });

  test('names a question chat by its session id', () => {
    expect(requestOriginLabel('dchat_odec_1__q1', 'chat-launcher')).toBe('Question chat');
  });

  test('covers a thread that is not loaded and any other chat', () => {
    expect(requestOriginLabel('otask_gone', 'chat-launcher')).toBe('Thread');
    expect(requestOriginLabel('chat-other', 'chat-launcher')).toBe('Chat');
  });
});
