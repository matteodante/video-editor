export const pendingMediaRequests = new Map<string, Promise<string>>()

export function clearPendingMediaRequests(): void {
  pendingMediaRequests.clear()
}
