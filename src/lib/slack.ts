import type { SlackAccount, SlackChannel, SlackConversationKind, SlackTokenKind } from './types';

/** "#" belongs to channels only; a DM's name is a person. */
export function slackConversationName(name: string, kind: SlackConversationKind): string {
  return kind === 'dm' || kind === 'group_dm' ? name : `#${name}`;
}

export function groupSlackChannels(
  channels: SlackChannel[]
): { label: string; channels: SlackChannel[] }[] {
  return [
    {
      label: 'Channels',
      channels: channels.filter((c) => c.kind !== 'dm' && c.kind !== 'group_dm')
    },
    { label: 'Group DMs', channels: channels.filter((c) => c.kind === 'group_dm') },
    { label: 'Direct messages', channels: channels.filter((c) => c.kind === 'dm') }
  ].filter((group) => group.channels.length > 0);
}

export function slackConnectionLabel(account: SlackAccount, tokenKind: SlackTokenKind | null): string {
  if (tokenKind === 'bot') return `Connected as ${account.user} (bot)`;
  return ['Connected as ' + account.user, account.team].filter(Boolean).join(' · ');
}

export interface SlackPostDescription {
  from: string | null;
  to: string;
  isReply: boolean;
  /** Raw ID of a recipient that could not be confirmed. */
  unconfirmedId: string | null;
}

/** Records saved before `recipient` and `posting_as` existed only carry the raw channel. */
export function describeSlackPost(payload: Record<string, any>): SlackPostDescription {
  const recipient = payload.recipient;
  const author = payload.posting_as;

  let from: string | null = null;
  if (author?.kind === 'user') {
    from = author.name ? `@${author.name}` : 'You';
  } else if (author?.kind === 'bot') {
    from = author.name ? `@${author.name} (bot)` : 'Bot';
  }

  let to = String(payload.channel ?? '');
  if (recipient?.kind === 'channel' || recipient?.kind === 'private_channel') {
    to = `#${recipient.label}`;
  } else if (recipient?.kind === 'dm') {
    to = `${recipient.label} (direct message)`;
  } else if (recipient?.kind === 'group_dm') {
    to = `${recipient.label} (group DM)`;
  } else if (recipient) {
    to = recipient.id;
  }

  return {
    from,
    to,
    isReply: Boolean(payload.thread_ts),
    unconfirmedId: recipient?.kind === 'unknown' ? recipient.id : null
  };
}

export function describeSlackDmAccess(payload: Record<string, any>): string {
  const conversation = payload.conversation;
  if (!conversation?.label) return 'This agent wants to read one of your direct messages.';
  const what = conversation.kind === 'group_dm' ? 'group DM' : 'DM';
  return `This agent wants to read your ${what} with ${conversation.label}.`;
}

/** Who a draft still notifies: a mention only survives while its `@Name` is in the text. */
export function slackPingedNames(text: string, mentions: unknown): string[] {
  if (!Array.isArray(mentions)) return [];
  return mentions.map((m) => String(m.name)).filter((name) => text.includes(`@${name}`));
}

/** What the agent is told when the user sends a Slack draft back instead of approving it. */
export function slackRevisionRequest(revision: {
  prompt: string;
  destination?: SlackChannel | null;
  editedText?: string | null;
  mentions?: unknown;
}): string {
  const { prompt, destination, editedText, mentions } = revision;
  const parts = [
    'Not sent: the user wants this Slack message changed first. Revise it and call slack_post again.'
  ];
  if (prompt.trim()) parts.push(`Requested changes: ${prompt.trim()}`);
  if (destination) {
    const name = slackConversationName(destination.name, destination.kind);
    parts.push(`The user changed the destination to ${name} (channel ${destination.id}).`);
  }
  if (editedText != null) {
    parts.push(`Start from the user's edited draft:\n"""\n${editedText}\n"""`);
  }
  if (Array.isArray(mentions) && mentions.length > 0) {
    const ids = mentions.map((m) => `@${m.name} = <@${m.id}>`).join(', ');
    parts.push(`Keep notifying people by writing their ID: ${ids}.`);
  }
  return parts.join('\n\n');
}
