import { createContext, useContext } from 'react'
import { VideoSourcePool, getGlobalVideoSourcePool } from './VideoSourcePool'

const VideoSourcePoolContext = createContext<VideoSourcePool | null>(null)

export function useVideoSourcePool(): VideoSourcePool {
  const contextPool = useContext(VideoSourcePoolContext)
  return contextPool ?? getGlobalVideoSourcePool()
}
