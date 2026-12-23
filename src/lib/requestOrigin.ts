/** Where a permission or approval request with no thread on its Card came from. */
export function requestOriginLabel(
  chatId: string | null | undefined,
  launcherChatId: string | null | undefined
): string {
  if (!chatId || chatId === launcherChatId) return 'Roger';
  if (chatId.startsWith('dchat_')) return 'Question chat';
  if (chatId.startsWith('otask_')) return 'Thread';
  return 'Chat';
}
