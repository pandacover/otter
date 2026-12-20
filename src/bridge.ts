import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'

export async function call<T = unknown>(service: string, action: string, payload: Record<string, unknown> = {}): Promise<T> {
  try {
    return await invoke<T>('dispatch', { service, action, payload })
  } catch (reason) {
    throw reason instanceof Error ? reason : new Error(String(reason))
  }
}

export function on<T>(service: string, handler: (payload: T) => void): Promise<() => void> {
  return listen<T>('zero:' + service, event => handler(event.payload))
}
