import { expect, it, vi } from 'vitest'
import { DraftWrites } from './writes'

it('flushes to the latest edit even when another save is pending', async () => {
  const snapshots: string[] = []
  let value = 'first'
  let resolve!: () => void
  const writes = new DraftWrites(async () => {
    snapshots.push(value)
    if (value === 'first') await new Promise<void>(ok => { resolve = ok })
  }, vi.fn())

  writes.change()
  const old = writes.flush()
  value = 'intermediate'
  writes.change()
  value = 'latest'
  writes.change()
  const now = writes.flush()
  expect(snapshots).toEqual(['first'])
  resolve()
  await Promise.all([old, now])
  expect(snapshots).toEqual(['first', 'latest'])
  expect(writes.dirty).toBe(false)
})

it('does not mark a failed edit saved or retry it automatically', async () => {
  vi.useFakeTimers()
  try {
    const report = vi.fn()
    const save = vi.fn().mockRejectedValueOnce('Disk full').mockResolvedValueOnce(undefined)
    const writes = new DraftWrites(save, report)
    writes.change()
    await vi.runAllTimersAsync()
    expect(report).toHaveBeenCalledWith('Disk full')
    expect(save).toHaveBeenCalledOnce()
    expect(writes.dirty).toBe(true)
    await writes.flush()
    expect(writes.dirty).toBe(false)
  } finally {
    vi.useRealTimers()
  }
})
