import { describe, expect, test } from 'bun:test';
import {
  describeSlackDmAccess,
  describeSlackPost,
  groupSlackChannels,
  slackConnectionLabel,
  slackConversationName,
  slackPingedNames,
  slackRevisionRequest
} from '../src/lib/slack';
import type { SlackChannel, SlackConversationKind } from '../src/lib/types';

function post(kind: string, label: string, extra: Record<string, unknown> = {}) {
  return describeSlackPost({
    channel: 'C123',
    text: 'hi',
    thread_ts: null,
    recipient: { id: 'C123', label, kind },
    posting_as: { name: 'leon', kind: 'user' },
    ...extra
  });
}

describe('describeSlackPost', () => {
  test('names each kind of recipient, with # for channels only', () => {
    expect(post('channel', 'engineering').to).toBe('#engineering');
    expect(post('private_channel', 'leads').to).toBe('#leads');
    expect(post('dm', 'Sam Smith').to).toBe('Sam Smith (direct message)');
    expect(post('group_dm', 'Sam, Priya').to).toBe('Sam, Priya (group DM)');
  });

  test('says who is posting', () => {
    expect(post('channel', 'eng').from).toBe('@leon');
    expect(post('channel', 'eng', { posting_as: { name: 'roger', kind: 'bot' } }).from).toBe(
      '@roger (bot)'
    );
    expect(post('channel', 'eng', { posting_as: { name: null, kind: 'user' } }).from).toBe('You');
  });

  test('flags an unconfirmed recipient with its raw ID', () => {
    const described = post('unknown', 'C123');
    expect(described.to).toBe('C123');
    expect(described.unconfirmedId).toBe('C123');
    expect(post('channel', 'eng').unconfirmedId).toBeNull();
  });

  test('marks thread replies', () => {
    expect(post('channel', 'eng', { thread_ts: '1700000000.000100' }).isReply).toBe(true);
    expect(post('channel', 'eng').isReply).toBe(false);
  });

  test('renders older records without a recipient and adds no # to an ID', () => {
    expect(describeSlackPost({ channel: 'C123', text: 'hi' })).toEqual({
      from: null,
      to: 'C123',
      isReply: false,
      unconfirmedId: null
    });
  });
});

describe('describeSlackDmAccess', () => {
  test('names the conversation', () => {
    expect(describeSlackDmAccess({ conversation: { id: 'D1', label: 'Sam Smith', kind: 'dm' } })).toBe(
      'This agent wants to read your DM with Sam Smith.'
    );
    expect(
      describeSlackDmAccess({ conversation: { id: 'G1', label: 'Sam, Priya', kind: 'group_dm' } })
    ).toBe('This agent wants to read your group DM with Sam, Priya.');
  });
});

describe('conversation and account labels', () => {
  const channel = (id: string, kind: SlackConversationKind): SlackChannel => ({ id, name: id, kind });

  test('prefixes # for channels only', () => {
    expect(slackConversationName('eng', 'private_channel')).toBe('#eng');
    expect(slackConversationName('Sam Smith', 'dm')).toBe('Sam Smith');
    expect(slackConversationName('Sam, Priya', 'group_dm')).toBe('Sam, Priya');
  });

  test('groups channels, then group DMs, then DMs, skipping empty groups', () => {
    const groups = groupSlackChannels([
      channel('D1', 'dm'),
      channel('C1', 'channel'),
      channel('C2', 'private_channel')
    ]);
    expect(groups.map((g) => [g.label, g.channels.map((c) => c.id)])).toEqual([
      ['Channels', ['C1', 'C2']],
      ['Direct messages', ['D1']]
    ]);
  });

  test('distinguishes a bot token from your own', () => {
    expect(slackConnectionLabel({ user: 'leon', team: 'Acme' }, 'user')).toBe(
      'Connected as leon · Acme'
    );
    expect(slackConnectionLabel({ user: 'roger', team: 'Acme' }, 'bot')).toBe(
      'Connected as roger (bot)'
    );
  });
});

describe('slackPingedNames', () => {
  test('lists only the mentions still written in the draft', () => {
    const mentions = [
      { id: 'U1', name: 'Kate Cleavely' },
      { id: 'U2', name: 'Sam' }
    ];
    expect(slackPingedNames('Hi @Kate Cleavely', mentions)).toEqual(['Kate Cleavely']);
    expect(slackPingedNames('Hi Kate', mentions)).toEqual([]);
    expect(slackPingedNames('Hi @Sam', undefined)).toEqual([]);
  });
});

describe('slackRevisionRequest', () => {
  test('asks for a new slack_post with the requested changes', () => {
    const request = slackRevisionRequest({ prompt: ' put it in product ' });
    expect(request).toContain('call slack_post again');
    expect(request).toContain('Requested changes: put it in product');
    expect(request).not.toContain('destination');
    expect(request).not.toContain('edited draft');
  });

  test("carries the user's own edits so the redraft keeps them", () => {
    const request = slackRevisionRequest({
      prompt: 'shorter',
      destination: { id: 'C1', name: 'product', kind: 'channel' },
      editedText: 'Hi @Kate',
      mentions: [{ id: 'U1', name: 'Kate' }]
    });
    expect(request).toContain('#product (channel C1)');
    expect(request).toContain('Hi @Kate');
    expect(request).toContain('@Kate = <@U1>');
  });
});
