export interface TimedPacket<Self> {
  readonly timestamp: number
  readonly duration: number
  clone(options: { timestamp: number; duration: number }): Self
}

export function clampPacketToTimeline<T extends TimedPacket<T>>(packet: T): T | null {
  const end = packet.timestamp + packet.duration
  if (end <= 0) return null
  if (packet.timestamp >= 0) return packet
  return packet.clone({ timestamp: 0, duration: end })
}
