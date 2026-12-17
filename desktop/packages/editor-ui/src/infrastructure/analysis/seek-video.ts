export async function seekVideo(
  video: HTMLVideoElement,
  timeSec: number,
  timeoutMs = 1500,
): Promise<void> {
  const epsilon = 0.05
  if (Math.abs(video.currentTime - timeSec) <= epsilon) return

  return new Promise<void>((resolve, reject) => {
    let settled = false

    const cleanup = () => {
      video.removeEventListener('seeked', onSeeked)
      video.removeEventListener('error', onError)
      clearTimeout(timeout)
    }
    const finish = (error?: Error) => {
      if (settled) return
      settled = true
      cleanup()
      if (error) reject(error)
      else resolve()
    }
    const onSeeked = () => {
      if (Math.abs(video.currentTime - timeSec) > epsilon) {
        finish(new Error(`Video seek landed at ${video.currentTime} instead of ${timeSec}`))
        return
      }
      finish()
    }
    const onError = () => finish(new Error(`Video seek failed at ${timeSec}`))
    const timeout = setTimeout(() => {
      finish(new Error(`Video seek timed out at ${timeSec}`))
    }, timeoutMs)

    video.addEventListener('seeked', onSeeked)
    video.addEventListener('error', onError)
    try {
      video.currentTime = timeSec
    } catch (error) {
      finish(error instanceof Error ? error : new Error(`Video seek failed at ${timeSec}`))
    }
  })
}
