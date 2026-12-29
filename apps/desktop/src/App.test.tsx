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

  it('unlistens and ignores late callbacks on unmount', async () => {
    const view = render(<App />)
    await waitFor(() => expect(mocks.subscribe).toHaveBeenCalledOnce())

    view.unmount()
    expect(unlisten).toHaveBeenCalledOnce()
    act(() => callbacks.fault('late fault'))
    expect(screen.queryByRole('alert')).not.toBeInTheDocument()
  })
})
