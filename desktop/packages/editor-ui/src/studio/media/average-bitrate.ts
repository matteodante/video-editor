export function computeAverageBitrate(
  fileSizeBytes: number | null | undefined,
  durationSeconds: number,
): number {
  if (!fileSizeBytes || !Number.isFinite(fileSizeBytes) || fileSizeBytes <= 0) return 0
  if (!Number.isFinite(durationSeconds) || durationSeconds <= 0) return 0
  return Math.round((fileSizeBytes * 8) / durationSeconds)
}
