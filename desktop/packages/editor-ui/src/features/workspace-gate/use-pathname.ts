import { useSyncExternalStore } from 'react'

type PathnameListener = () => void

const listeners = new Set<PathnameListener>()
let patched = false

function notify() {
  for (const listener of listeners) {
    listener()
  }
}

function ensurePatched() {
  if (patched || typeof window === 'undefined') return
  patched = true

  const originalPush = window.history.pushState.bind(window.history)
  const originalReplace = window.history.replaceState.bind(window.history)

  window.history.pushState = function (...args) {
    originalPush(...args)
    notify()
  }
  window.history.replaceState = function (...args) {
    originalReplace(...args)
    notify()
  }
  window.addEventListener('popstate', notify)
}

function subscribe(listener: PathnameListener): () => void {
  ensurePatched()
  listeners.add(listener)
  return () => {
    listeners.delete(listener)
  }
}

function getSnapshot(): string {
  return typeof window === 'undefined' ? '/' : window.location.pathname
}

function getServerSnapshot(): string {
  return '/'
}

export function usePathname(): string {
  return useSyncExternalStore(subscribe, getSnapshot, getServerSnapshot)
}
