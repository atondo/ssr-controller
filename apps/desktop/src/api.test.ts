import { beforeEach, describe, expect, it, vi } from 'vitest'

const { invoke, listen } = vi.hoisted(() => ({ invoke: vi.fn(), listen: vi.fn() }))

vi.mock('@tauri-apps/api/core', () => ({ invoke }))
vi.mock('@tauri-apps/api/event', () => ({ listen }))

import { controllerApi } from './api'

describe('controllerApi.subscribe', () => {
  beforeEach(() => { listen.mockReset(); invoke.mockReset() })

  it('subscribes to controller events and unlistens all registrations', async () => {
    const unlisteners = [vi.fn(), vi.fn(), vi.fn(), vi.fn(), vi.fn()]
    const callbacks = new Map<string, (event: { payload: unknown }) => void>()
    listen.mockImplementation(async (name, handler) => {
      callbacks.set(name, handler)
      return unlisteners[callbacks.size - 1]
    })
    const listeners = {
      status: vi.fn(),
      connection: vi.fn(),
      fault: vi.fn(),
      rooms: vi.fn(),
      nodesError: vi.fn(),
    }

    const stop = await controllerApi.subscribe(listeners)

    expect(listen.mock.calls.map(([name]) => name)).toEqual([
      'controller-status',
      'connection-state',
      'controller-fault',
      'controller-rooms',
      'controller-nodes-error',
    ])
    callbacks.get('controller-status')?.({ payload: { ok: true, ssr: 1 } })
    callbacks.get('connection-state')?.({ payload: { phase: 'connected' } })
    callbacks.get('controller-fault')?.({ payload: 'watchdog' })
    callbacks.get('controller-rooms')?.({ payload: [] })
    callbacks.get('controller-nodes-error')?.({ payload: 'NODES failed' })
    expect(listeners.status).toHaveBeenCalledWith({ ok: true, ssr: 1 })
    expect(listeners.connection).toHaveBeenCalledWith({ phase: 'connected' })
    expect(listeners.fault).toHaveBeenCalledWith('watchdog')
    expect(listeners.rooms).toHaveBeenCalledWith([])
    expect(listeners.nodesError).toHaveBeenCalledWith('NODES failed')

    stop()
    unlisteners.forEach((unlisten) => expect(unlisten).toHaveBeenCalledOnce())
  })

  it('invokes mesh commands with backend argument names and shapes', async () => {
    invoke.mockResolvedValue(undefined)

    await controllerApi.listRooms()
    await controllerApi.renameRoom(7, 'Lobby')
    await controllerApi.getTargetStatus(7)
    await controllerApi.setTargetState(7, true)
    await controllerApi.startTargetPulse(7, 1250)
    await controllerApi.setTargetWatchdog(7, 5000)
    await controllerApi.setStatusInterval(7000)
    await controllerApi.getStatusInterval()
    await controllerApi.refreshNodes()
    await controllerApi.provisionUsb({ role: 'NODE', device_id: '7', motel_id: 3, channel: 6, network_key: 'a'.repeat(64) })

    expect(invoke.mock.calls).toEqual([
      ['list_rooms'],
      ['rename_room', { target: 7, deviceName: 'Lobby' }],
      ['get_target_status', { target: 7 }],
      ['set_target_state', { target: 7, state: true }],
      ['start_target_pulse', { target: 7, ms: 1250 }],
      ['set_target_watchdog', { target: 7, ms: 5000 }],
      ['set_status_interval', { ms: 7000 }],
      ['get_status_interval'],
      ['refresh_nodes'],
      ['provision_usb', { role: 'NODE', device_id: '7', motel_id: 3, channel: 6, network_key: 'a'.repeat(64) }],
    ])
  })
})
