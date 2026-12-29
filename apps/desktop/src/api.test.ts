import { beforeEach, describe, expect, it, vi } from 'vitest'

const { listen } = vi.hoisted(() => ({ listen: vi.fn() }))

vi.mock('@tauri-apps/api/event', () => ({ listen }))

import { controllerApi } from './api'

describe('controllerApi.subscribe', () => {
  beforeEach(() => listen.mockReset())

  it('subscribes to controller events and unlistens all registrations', async () => {
    const unlisteners = [vi.fn(), vi.fn(), vi.fn()]
    const callbacks = new Map<string, (event: { payload: unknown }) => void>()
    listen.mockImplementation(async (name, handler) => {
      callbacks.set(name, handler)
      return unlisteners[callbacks.size - 1]
    })
    const listeners = {
      status: vi.fn(),
      connection: vi.fn(),
      fault: vi.fn(),
    }

    const stop = await controllerApi.subscribe(listeners)

    expect(listen.mock.calls.map(([name]) => name)).toEqual([
      'controller-status',
      'connection-state',
      'controller-fault',
    ])
    callbacks.get('controller-status')?.({ payload: { ok: true, ssr: 1 } })
    callbacks.get('connection-state')?.({ payload: { phase: 'connected' } })
    callbacks.get('controller-fault')?.({ payload: 'watchdog' })
    expect(listeners.status).toHaveBeenCalledWith({ ok: true, ssr: 1 })
    expect(listeners.connection).toHaveBeenCalledWith({ phase: 'connected' })
    expect(listeners.fault).toHaveBeenCalledWith('watchdog')

    stop()
    unlisteners.forEach((unlisten) => expect(unlisten).toHaveBeenCalledOnce())
  })
})
