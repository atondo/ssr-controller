import '@testing-library/jest-dom/vitest'
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { ConnectionState, ControllerStatus } from './api'

const mocks = vi.hoisted(() => ({
  subscribe: vi.fn(),
  listPorts: vi.fn(),
  listEvents: vi.fn(),
  listSettings: vi.fn(),
  connect: vi.fn(),
  disconnect: vi.fn(),
  setState: vi.fn(),
  startPulse: vi.fn(),
  setWatchdog: vi.fn(),
  getStatus: vi.fn(),
  listRooms: vi.fn(),
  renameRoom: vi.fn(),
  getTargetStatus: vi.fn(),
  setTargetState: vi.fn(),
  startTargetPulse: vi.fn(),
  setTargetWatchdog: vi.fn(),
  provisionUsb: vi.fn(),
  refreshNodes: vi.fn(),
}))

vi.mock('./api', async (importOriginal) => {
  const actual = await importOriginal<typeof import('./api')>()
  return { ...actual, controllerApi: mocks }
})

import App from './App'

const status = (overrides: Partial<ControllerStatus> = {}): ControllerStatus => ({
  ok: true,
  ssr: 0,
  pulse_active: false,
  watchdog_ms: 0,
  uptime_ms: 42_000,
  fault: '',
  ...overrides,
})

let callbacks: {
  status: (status: ControllerStatus) => void
  connection: (state: ConnectionState) => void
  fault: (fault: string) => void
}
let unlisten: ReturnType<typeof vi.fn>

beforeEach(() => {
  vi.useRealTimers()
  callbacks = { status: vi.fn(), connection: vi.fn(), fault: vi.fn() }
  unlisten = vi.fn()
  mocks.subscribe.mockImplementation(async (listeners) => {
    callbacks = listeners
    return unlisten
  })
  mocks.listPorts.mockResolvedValue([{ name: '/dev/ttyACM0', serial_number: 'c3', vendor_id: 0x303a, product_id: 0x1001 }])
  mocks.listEvents.mockResolvedValue([])
  mocks.listSettings.mockResolvedValue([])
  mocks.connect.mockResolvedValue({ phase: 'connected', port: '/dev/ttyACM0', error: null })
  mocks.disconnect.mockResolvedValue({ phase: 'manually_disconnected', port: null, error: null })
  mocks.setState.mockResolvedValue(undefined)
  mocks.startPulse.mockResolvedValue(undefined)
  mocks.setWatchdog.mockResolvedValue(undefined)
  mocks.getStatus.mockResolvedValue(status())
  mocks.listRooms.mockResolvedValue([])
  mocks.renameRoom.mockResolvedValue(undefined)
  mocks.getTargetStatus.mockResolvedValue(undefined)
  mocks.setTargetState.mockResolvedValue(undefined)
  mocks.startTargetPulse.mockResolvedValue(undefined)
  mocks.setTargetWatchdog.mockResolvedValue(undefined)
  mocks.provisionUsb.mockResolvedValue(undefined)
  mocks.refreshNodes.mockResolvedValue(undefined)
})

afterEach(() => {
  cleanup()
  vi.clearAllMocks()
  vi.useRealTimers()
})

async function renderConnected() {
  render(<App />)
  await userEvent.click(await screen.findByRole('button', { name: 'Connect' }))
  act(() => callbacks.connection({ phase: 'connected', port: '/dev/ttyACM0', error: null }))
  act(() => callbacks.status(status()))
  await screen.findByText('OFF')
}

describe('App', () => {
  it('connects, disconnects, and renders emitted state', async () => {
    await renderConnected()

    expect(mocks.connect).toHaveBeenCalledWith(null)
    expect(screen.getByRole('switch', { name: 'Toggle SSR output' })).toBeEnabled()
    expect(mocks.getStatus).toHaveBeenCalled()

    await userEvent.click(screen.getByRole('button', { name: 'Disconnect' }))
    expect(mocks.disconnect).toHaveBeenCalledOnce()
    expect(screen.getByRole('switch', { name: 'Toggle SSR output' })).toBeDisabled()
    expect(screen.getByText('manually disconnected')).toBeInTheDocument()
  })

  it('renders invoke and firmware errors', async () => {
    mocks.connect.mockRejectedValueOnce(new Error('serial unavailable'))
    render(<App />)

    await userEvent.click(await screen.findByRole('button', { name: 'Connect' }))
    expect(await screen.findByRole('alert')).toHaveTextContent('serial unavailable')

    act(() => callbacks.fault('watchdog'))
    expect(screen.getByRole('alert')).toHaveTextContent('Firmware fault: watchdog')
  })

  it('updates SSR, pulse, and watchdog controls from commands and events', async () => {
    await renderConnected()
    const user = userEvent.setup()

    await user.click(screen.getByRole('switch', { name: 'Toggle SSR output' }))
    expect(mocks.setState).toHaveBeenCalledWith(true)
    act(() => callbacks.status(status({ ssr: 1 })))
    expect(screen.getByText('ON')).toBeInTheDocument()

    await user.click(screen.getByRole('button', { name: 'Start pulse' }))
    await user.click(screen.getByRole('button', { name: 'Confirm pulse' }))
    expect(mocks.startPulse).toHaveBeenCalledWith(1000)
    act(() => callbacks.status(status({ ssr: 1, pulse_active: true })))
    expect(screen.getByText('Active')).toBeInTheDocument()
    act(() => callbacks.status(status({ ssr: 0, pulse_active: false })))
    expect(screen.getByText('Idle')).toBeInTheDocument()
  })

  it('does not auto-connect after manual disconnect while timers advance', async () => {
    await renderConnected()
    vi.useFakeTimers()

    fireEvent.click(screen.getByRole('button', { name: 'Disconnect' }))
    await act(async () => vi.advanceTimersByTimeAsync(60_000))

    expect(mocks.connect).toHaveBeenCalledTimes(1)
    expect(mocks.disconnect).toHaveBeenCalledOnce()
    expect(screen.getByText('manually disconnected')).toBeInTheDocument()
  })

  it('renders and controls MASTER rooms with persisted names and event room', async () => {
    const room = { device_id: '7', device_name: '7', desired_state: 0, last_known_state: 0 as const, rssi: -72, hops: 2, online: true, last_seen_utc: null }
    mocks.listRooms.mockResolvedValue([room])
    mocks.getStatus.mockResolvedValue(status({ role: 'MASTER' }))
    mocks.listEvents.mockResolvedValue([{ id: 1, ts_utc: '2026-01-01T00:00:00Z', source: 'mesh', action: 'SET', state: 1, pulse_ms: null, watchdog_ms: null, fault: null, raw_json: null, device_id: '7' }])
    await renderConnected()

    await userEvent.clear(screen.getByLabelText('Room name for 7'))
    await userEvent.type(screen.getByLabelText('Room name for 7'), 'Lobby')
    await userEvent.click(screen.getByRole('button', { name: 'Save' }))
    expect(mocks.renameRoom).toHaveBeenCalledWith(7, 'Lobby')
    expect(screen.getByText('-72 dBm · Good signal · 2 hops')).toBeInTheDocument()
    expect(screen.getByText('Hab 7')).toBeInTheDocument()

    act(() => callbacks.status(status({ role: 'MASTER', target: 7, action: 'ACK', ssr: 1, rssi: -72, hops: 2 })))
    expect(mocks.getTargetStatus).not.toHaveBeenCalled()
  })

  it('provisions a NODE without displaying or logging its key', async () => {
    await renderConnected()
    const user = userEvent.setup()
    await user.click(screen.getByRole('button', { name: 'Provision USB device' }))
    await user.click(screen.getByRole('combobox', { name: 'Provision role' }))
    await user.click(await screen.findByRole('option', { name: 'NODE' }))
    await user.clear(screen.getByLabelText('Device ID'))
    await user.type(screen.getByLabelText('Device ID'), '7')
    await user.type(screen.getByLabelText('Network key'), 'a'.repeat(64))
    await user.click(screen.getByRole('button', { name: /^Provision$/ }))

    expect(mocks.provisionUsb).toHaveBeenCalledWith({ role: 'NODE', device_id: '7', motel_id: 1, channel: 1, network_key: 'a'.repeat(64) })
    expect(screen.getByRole('alert')).toHaveTextContent('NODE_INFO')
    expect(screen.queryByText('a'.repeat(64))).not.toBeInTheDocument()
  })

  it('unlistens and ignores late callbacks on unmount', async () => {
    const view = render(<App />)
    await waitFor(() => expect(mocks.subscribe).toHaveBeenCalledOnce())

    view.unmount()
    expect(unlisten).toHaveBeenCalledOnce()
    act(() => callbacks.fault('late fault'))
    expect(screen.queryByRole('alert')).not.toBeInTheDocument()
  })
})
