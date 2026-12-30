import '@testing-library/jest-dom/vitest'
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { ConnectionState, ControllerStatus, Room } from './api'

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
  getStatusInterval: vi.fn(),
  setStatusInterval: vi.fn(),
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
  rooms: (rooms: Room[]) => void
  nodesError: (error: string) => void
}
let unlisten: ReturnType<typeof vi.fn>

beforeEach(() => {
  vi.useRealTimers()
  callbacks = { status: vi.fn(), connection: vi.fn(), fault: vi.fn(), rooms: vi.fn(), nodesError: vi.fn() }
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
  mocks.refreshNodes.mockResolvedValue([])
  mocks.getStatusInterval.mockResolvedValue(5000)
  mocks.setStatusInterval.mockResolvedValue(undefined)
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

  it('keeps connected room controls enabled when connected event wins the connect race', async () => {
    let finishConnect: ((state: ConnectionState) => void) | undefined
    const connectPromise = new Promise<ConnectionState>((resolve) => { finishConnect = resolve })
    mocks.connect.mockReturnValueOnce(connectPromise)
    mocks.getStatus.mockResolvedValue(status({ role: 'MASTER', action: 'NODE_INFO' }))
    render(<App />)

    await userEvent.click(await screen.findByRole('button', { name: 'Connect' }))
    act(() => callbacks.connection({ phase: 'connected', port: '/dev/ttyACM0', error: null }))
    act(() => callbacks.status(status({ role: 'MASTER', device_id: 1, action: 'NODE_INFO' })))
    act(() => callbacks.rooms([{ device_id: '101', device_name: '101', desired_ssr: 0, reported_ssr: 0, rssi: -60, hops: 1, online: true, last_seen_utc: null }]))
    act(() => finishConnect?.({ phase: 'connecting', port: null, error: null }))

    const roomSwitch = await screen.findByRole('switch', { name: 'Toggle room Hab 101' })
    expect(roomSwitch).toBeEnabled()
    expect(roomSwitch).toHaveAttribute('data-connected', 'true')
    expect(roomSwitch).toHaveAttribute('data-online', 'true')
    expect(roomSwitch).toHaveAttribute('data-pending', 'false')
  })

  it('renders invoke and firmware errors', async () => {
    mocks.connect.mockRejectedValueOnce(new Error('serial unavailable'))
    render(<App />)

    await userEvent.click(await screen.findByRole('button', { name: 'Connect' }))
    expect(await screen.findByRole('alert')).toHaveTextContent('serial unavailable')

    act(() => callbacks.fault('watchdog'))
    expect(screen.getByRole('alert')).toHaveTextContent('Firmware fault: watchdog')
  })

  it('renders and logs subscription failures', async () => {
    const consoleError = vi.spyOn(console, 'error').mockImplementation(() => undefined)
    mocks.subscribe.mockRejectedValueOnce(new Error('listen denied'))
    render(<App />)

    expect(await screen.findByRole('alert')).toHaveTextContent('listen denied')
    expect(consoleError).toHaveBeenCalledWith('Controller subscription failed:', expect.objectContaining({ message: 'listen denied' }))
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

  it('switches role from emitted events without reload and renders MASTER rooms', async () => {
    const room = { device_id: '7', device_name: '7', desired_ssr: 0, reported_ssr: 0 as const, rssi: -67, hops: 3, online: true, last_seen_utc: null }
    mocks.listRooms.mockResolvedValue([room])
    await renderConnected()

    act(() => callbacks.status(status({ role: 'NODE', device_id: 7 })))
    expect(screen.getByText('NODE mode')).toBeInTheDocument()
    expect(screen.queryByRole('region', { name: 'Rooms' })).not.toBeInTheDocument()

    act(() => callbacks.status(status({ role: 'MASTER', device_id: 1 })))

    expect(await screen.findByRole('region', { name: 'Rooms' })).toBeInTheDocument()
    expect(await screen.findByText('-67 dBm · Good signal · 3 hops')).toBeInTheDocument()
    expect(screen.getByText('MASTER mode')).toBeInTheDocument()
  })

  it('hides LOCAL controls in MASTER mode and sends no local command', async () => {
    mocks.getStatus.mockResolvedValue(status({ role: 'MASTER' }))
    await renderConnected()

    expect(screen.queryByRole('switch', { name: 'Toggle SSR output' })).not.toBeInTheDocument()
    expect(screen.queryByRole('button', { name: 'Start pulse' })).not.toBeInTheDocument()
    expect(screen.queryByRole('combobox', { name: 'Watchdog' })).not.toBeInTheDocument()
    expect(mocks.setState).not.toHaveBeenCalled()
    expect(mocks.startPulse).not.toHaveBeenCalled()
    expect(mocks.setWatchdog).not.toHaveBeenCalled()
  })

  it('keeps LOCAL v1 controls working for a NODE role event', async () => {
    await renderConnected()

    act(() => callbacks.status(status({ role: 'NODE', device_id: 7 })))
    await userEvent.click(screen.getByRole('switch', { name: 'Toggle SSR output' }))

    expect(screen.getByText('NODE mode')).toBeInTheDocument()
    expect(screen.queryByRole('region', { name: 'Rooms' })).not.toBeInTheDocument()
    expect(mocks.setState).toHaveBeenCalledWith(true)
    expect(mocks.refreshNodes).not.toHaveBeenCalled()
  })

  it('renders and controls MASTER rooms with persisted names and event room', async () => {
    const room = { device_id: '7', device_name: '7', desired_ssr: 0, reported_ssr: 0 as const, rssi: -72, hops: 2, online: true, last_seen_utc: null }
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

  it('clears room pending after enriched ACK terminal event', async () => {
    const room = { device_id: '7', device_name: '7', desired_ssr: 0, reported_ssr: 0 as const, rssi: -72, hops: 2, online: true, last_seen_utc: null }
    mocks.listRooms.mockResolvedValue([room])
    mocks.getStatus.mockResolvedValue(status({ role: 'MASTER' }))
    await renderConnected()

    await userEvent.click(screen.getByRole('switch', { name: 'Toggle room Hab 7' }))
    act(() => callbacks.status(status({ role: 'MASTER', target: 7, action: 'PENDING', msg_id: 41 })))
    expect(screen.getByText('Pending — awaiting mesh response or timeout.')).toBeInTheDocument()

    act(() => callbacks.status(status({ role: 'MASTER', target: 7, action: 'ACK', msg_id: 41, ssr: 1 })))

    expect(screen.queryByText('Pending — awaiting mesh response or timeout.')).not.toBeInTheDocument()
  })

  it('clears room pending after timeout and shows backend error', async () => {
    const room = { device_id: '8', device_name: '8', desired_ssr: 0, reported_ssr: 0 as const, rssi: -72, hops: 2, online: true, last_seen_utc: null }
    mocks.listRooms.mockResolvedValue([room])
    mocks.getStatus.mockResolvedValue(status({ role: 'MASTER' }))
    await renderConnected()

    await userEvent.click(screen.getByRole('switch', { name: 'Toggle room Hab 8' }))
    act(() => callbacks.status(status({ role: 'MASTER', target: 8, action: 'PENDING', msg_id: 42 })))
    expect(screen.getByText('Pending — awaiting mesh response or timeout.')).toBeInTheDocument()

    act(() => callbacks.status(status({ ok: false, role: 'MASTER', target: 8, action: 'TIMEOUT', msg_id: 42, error: 'mesh timeout' })))

    expect(screen.queryByText('Pending — awaiting mesh response or timeout.')).not.toBeInTheDocument()
    expect(screen.getByRole('alert')).toHaveTextContent('mesh timeout')
  })

  it('clears room pending when target command invoke rejects', async () => {
    const room = { device_id: '9', device_name: '9', desired_ssr: 0, reported_ssr: 0 as const, rssi: -72, hops: 2, online: true, last_seen_utc: null }
    mocks.listRooms.mockResolvedValue([room])
    mocks.getStatus.mockResolvedValue(status({ role: 'MASTER' }))
    mocks.setTargetState.mockRejectedValueOnce(new Error('write failed'))
    await renderConnected()

    await userEvent.click(screen.getByRole('switch', { name: 'Toggle room Hab 9' }))

    await waitFor(() => expect(screen.queryByText('Pending — awaiting mesh response or timeout.')).not.toBeInTheDocument())
    expect(screen.getByRole('alert')).toHaveTextContent('write failed')
    expect(screen.getByRole('switch', { name: 'Toggle room Hab 9' })).toBeEnabled()
  })

  it('updates rooms immediately after manual NODES refresh returns three rooms', async () => {
    const rooms = [101, 102, 103].map((deviceId) => ({ device_id: String(deviceId), device_name: String(deviceId), desired_ssr: 0, reported_ssr: 0 as const, rssi: -60, hops: 1, online: true, last_seen_utc: null }))
    mocks.getStatus.mockResolvedValue(status({ role: 'MASTER' }))
    mocks.refreshNodes.mockResolvedValue(rooms)
    await renderConnected()

    await userEvent.click(await screen.findByRole('button', { name: 'Resync nodes' }))

    expect(await screen.findByText('Hab 101')).toBeInTheDocument()
    expect(screen.getByText('Hab 102')).toBeInTheDocument()
    expect(screen.getByText('Hab 103')).toBeInTheDocument()
  })

  it('updates a room live from controller-rooms after NODE_UPDATE', async () => {
    mocks.getStatus.mockResolvedValue(status({ role: 'MASTER' }))
    await renderConnected()
    const initial = { device_id: '101', device_name: 'Office', desired_ssr: 0, reported_ssr: 0 as const, rssi: -60, hops: 1, online: true, last_seen_utc: null }

    act(() => callbacks.rooms([initial]))
    expect(screen.getByRole('switch', { name: 'Toggle room Office' })).not.toBeChecked()

    act(() => callbacks.rooms([{ ...initial, reported_ssr: 1 as const, rssi: -49, hops: 0 }]))

    expect(screen.getByRole('switch', { name: 'Toggle room Office' })).toBeChecked()
    expect(screen.getByText('-49 dBm · Strong signal · 0 hops')).toBeInTheDocument()
  })

  it('keeps another room switch enabled while Hab 102 is pending', async () => {
    const rooms = [101, 102].map((deviceId) => ({ device_id: String(deviceId), device_name: String(deviceId), desired_ssr: 0, reported_ssr: 0 as const, rssi: -60, hops: 1, online: true, last_seen_utc: null }))
    mocks.listRooms.mockResolvedValue(rooms)
    mocks.getStatus.mockResolvedValue(status({ role: 'MASTER' }))
    await renderConnected()

    await userEvent.click(screen.getByRole('switch', { name: 'Toggle room Hab 102' }))

    expect(screen.getByRole('switch', { name: 'Toggle room Hab 102' })).toBeDisabled()
    expect(screen.getByRole('switch', { name: 'Toggle room Hab 101' })).toBeEnabled()
  })

  it('searches rooms by name and ID', async () => {
    const rooms: Room[] = [
      { device_id: '101', device_name: 'Lobby', desired_ssr: 0, reported_ssr: 0, rssi: -60, hops: 1, online: true, last_seen_utc: null },
      { device_id: '202', device_name: 'Kitchen', desired_ssr: 0, reported_ssr: 0, rssi: -65, hops: 1, online: true, last_seen_utc: null },
    ]
    mocks.listRooms.mockResolvedValue(rooms)
    mocks.getStatus.mockResolvedValue(status({ role: 'MASTER' }))
    await renderConnected()

    const search = screen.getByRole('searchbox', { name: 'Search rooms' })
    await userEvent.type(search, 'lobb')
    expect(screen.getByText('Lobby')).toBeInTheDocument()
    expect(screen.queryByText('Kitchen')).not.toBeInTheDocument()

    await userEvent.clear(search)
    await userEvent.type(search, '202')
    expect(screen.getByText('Kitchen')).toBeInTheDocument()
    expect(screen.queryByText('Lobby')).not.toBeInTheDocument()
  })

  it('filters rooms by all, online, offline, and syncing status', async () => {
    const rooms: Room[] = [
      { device_id: '101', device_name: 'Online room', desired_ssr: 0, reported_ssr: 0, rssi: -60, hops: 1, online: true, last_seen_utc: null },
      { device_id: '102', device_name: 'Offline room', desired_ssr: 0, reported_ssr: 0, rssi: null, hops: null, online: false, last_seen_utc: null },
      { device_id: '103', device_name: 'Sync room', desired_ssr: 1, reported_ssr: 0, rssi: -70, hops: 2, online: true, last_seen_utc: null },
    ]
    mocks.listRooms.mockResolvedValue(rooms)
    mocks.getStatus.mockResolvedValue(status({ role: 'MASTER' }))
    await renderConnected()

    await userEvent.click(screen.getByRole('button', { name: 'Online' }))
    expect(screen.getByText('Online room')).toBeInTheDocument()
    expect(screen.getByText('Sync room')).toBeInTheDocument()
    expect(screen.queryByText('Offline room')).not.toBeInTheDocument()

    await userEvent.click(screen.getByRole('button', { name: 'Offline' }))
    expect(screen.getByText('Offline room')).toBeInTheDocument()
    expect(screen.queryByText('Online room')).not.toBeInTheDocument()

    await userEvent.click(screen.getByRole('button', { name: 'Sincronizando' }))
    expect(screen.getByText('Sync room')).toBeInTheDocument()
    expect(screen.queryByText('Offline room')).not.toBeInTheDocument()

    await userEvent.click(screen.getByRole('button', { name: 'Todas' }))
    expect(screen.getByText('Online room')).toBeInTheDocument()
    expect(screen.getByText('Offline room')).toBeInTheDocument()
    expect(screen.getByText('Sync room')).toBeInTheDocument()
  })

  it('shows syncing badge when desired and reported SSR differ', async () => {
    const room = { device_id: '101', device_name: '101', desired_ssr: 1, reported_ssr: 0 as const, rssi: -60, hops: 1, online: true, last_seen_utc: null }
    mocks.listRooms.mockResolvedValue([room])
    mocks.getStatus.mockResolvedValue(status({ role: 'MASTER' }))

    await renderConnected()

    expect(screen.getByText('Sincronizando...')).toBeInTheDocument()
  })

  it('replaces rooms from controller-rooms events and shows NODES errors', async () => {
    mocks.getStatus.mockResolvedValue(status({ role: 'MASTER' }))
    await renderConnected()
    const rooms = [101, 102, 103].map((deviceId) => ({ device_id: String(deviceId), device_name: String(deviceId), desired_ssr: 0, reported_ssr: 0 as const, rssi: null, hops: null, online: true, last_seen_utc: null }))

    act(() => callbacks.rooms(rooms))
    expect(screen.getByText('Hab 101')).toBeInTheDocument()
    act(() => callbacks.nodesError('NODES response timed out'))
    expect(screen.getByRole('alert')).toHaveTextContent('NODES response timed out')
    act(() => callbacks.rooms([]))
    expect(screen.getByText('No mesh rooms known. Run Resync nodes.')).toBeInTheDocument()
  })

  it('keeps MASTER room controls enabled across NODES ticks and target commands', async () => {
    const rooms = [101, 102, 103].map((deviceId) => ({ device_id: String(deviceId), device_name: String(deviceId), desired_ssr: 0, reported_ssr: 0 as const, rssi: -60, hops: 1, online: true, last_seen_utc: null }))
    mocks.getStatus.mockResolvedValue(status({ role: 'MASTER' }))
    await renderConnected()
    const user = userEvent.setup()

    act(() => callbacks.status(status({ role: 'MASTER', device_id: 1, action: 'NODE_INFO' })))
    act(() => callbacks.status(status({ role: 'MASTER', device_id: 1, action: 'SET_INTERVAL' })))
    act(() => callbacks.rooms(rooms))

    const roomSwitch = screen.getByRole('switch', { name: /Toggle room.*101/i })
    const roomCard = roomSwitch.closest('section')
    expect(roomCard).not.toBeNull()
    const pulseButton = Array.from(roomCard!.querySelectorAll('button')).find((button) => button.textContent === 'Pulse')
    expect(pulseButton).toBeDefined()
    expect(roomSwitch).toBeEnabled()
    expect(pulseButton).toBeEnabled()

    act(() => callbacks.rooms([...rooms]))
    expect(roomSwitch).toBeEnabled()

    let finishStatusInterval: (() => void) | undefined
    mocks.setStatusInterval.mockImplementationOnce(() => new Promise<void>((resolve) => { finishStatusInterval = resolve }))
    await user.click(screen.getByRole('combobox', { name: 'Status interval' }))
    await user.click(screen.getByRole('option', { name: '10 seconds' }))
    expect(roomSwitch).toBeEnabled()
    expect(pulseButton).toBeEnabled()
    act(() => finishStatusInterval?.())

    await user.click(roomSwitch)
    expect(mocks.setTargetState).toHaveBeenLastCalledWith(101, true)
    expect(roomSwitch).toBeDisabled()

    act(() => callbacks.status(status({ role: 'MASTER', target: 101, action: 'PENDING', msg_id: 41 })))
    const acknowledgedRooms = rooms.map((room) => room.device_id === '101' ? { ...room, desired_ssr: 1, reported_ssr: 1 as const } : room)
    mocks.listRooms.mockResolvedValueOnce(acknowledgedRooms)
    act(() => callbacks.status(status({ role: 'MASTER', target: 101, action: 'ACK', msg_id: 41, ssr: 1 })))
    act(() => callbacks.rooms(acknowledgedRooms))

    await waitFor(() => expect(roomSwitch).toBeEnabled())
    expect(roomSwitch).toHaveAttribute('aria-checked', 'true')
    expect(screen.getAllByText('Current state: ON')).toHaveLength(1)

    await user.click(roomSwitch)
    expect(mocks.setTargetState).toHaveBeenLastCalledWith(101, false)
  })

  it('does not poll NODES from frontend in MASTER mode', async () => {
    mocks.getStatus.mockResolvedValue(status({ role: 'MASTER' }))
    await renderConnected()
    await waitFor(() => expect(screen.getByRole('region', { name: 'Rooms' })).toBeInTheDocument())

    expect(mocks.refreshNodes).not.toHaveBeenCalled()
  })

  it('loads and applies status interval in milliseconds', async () => {
    mocks.getStatus.mockResolvedValue(status({ role: 'MASTER' }))
    mocks.getStatusInterval.mockResolvedValue(5000)
    await renderConnected()
    act(() => callbacks.connection({ phase: 'connected', port: '/dev/ttyACM0', error: null }))
    act(() => callbacks.status(status({ role: 'MASTER', action: 'SET_INTERVAL' })))
    expect(mocks.setStatusInterval).not.toHaveBeenCalled()

    const select = await screen.findByRole('combobox', { name: 'Status interval' })
    await userEvent.click(select)
    await userEvent.click(await screen.findByRole('option', { name: '10 seconds' }))

    expect(mocks.setStatusInterval).toHaveBeenCalledWith(10_000)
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
