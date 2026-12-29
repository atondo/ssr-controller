import { invoke } from '@tauri-apps/api/core'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'

export type ConnectionPhase =
  | 'disconnected'
  | 'connecting'
  | 'connected'
  | 'backoff'
  | 'manually_disconnected'

export interface PortCandidate {
  name: string
  serial_number: string | null
  vendor_id: number
  product_id: number
}

export interface ConnectionState {
  phase: ConnectionPhase
  port: string | null
  error: string | null
}

export interface ControllerStatus {
  ok: boolean
  ssr: 0 | 1
  pulse_active: boolean
  watchdog_ms: number
  uptime_ms: number
  fault: string
  error?: string | null
}

export interface ControllerEvent {
  id: number
  ts_utc: string
  source: string
  action: string
  state: number | null
  pulse_ms: number | null
  watchdog_ms: number | null
  fault: string | null
  raw_json: string | null
}

export interface ControllerListeners {
  status: (status: ControllerStatus) => void
  connection: (state: ConnectionState) => void
  fault: (fault: string) => void
}

export const controllerApi = {
  listPorts: () => invoke<PortCandidate[]>('list_ports'),
  connect: (port: string | null) => invoke<ConnectionState>('connect_port', { port }),
  disconnect: () => invoke<ConnectionState>('disconnect_port'),
  getStatus: () => invoke<ControllerStatus>('get_status'),
  setState: (state: boolean) => invoke<void>('set_state', { state }),
  startPulse: (ms: number) => invoke<void>('start_pulse', { ms }),
  setWatchdog: (ms: number) => invoke<void>('set_watchdog', { ms }),
  listEvents: (limit = 100) => invoke<ControllerEvent[]>('list_events', { limit }),
  listSettings: () => invoke<Array<[string, string]>>('list_settings'),
  async subscribe(listeners: ControllerListeners): Promise<UnlistenFn> {
    const unlisteners = await Promise.all([
      listen<ControllerStatus>('controller-status', (event) => listeners.status(event.payload)),
      listen<ConnectionState>('connection-state', (event) => listeners.connection(event.payload)),
      listen<string>('controller-fault', (event) => listeners.fault(event.payload)),
    ])
    return () => unlisteners.forEach((unlisten) => unlisten())
  },
}

export function errorMessage(error: unknown): string {
  if (error instanceof Error) return error.message
  if (typeof error === 'string') return error
  return 'Unexpected controller error'
}
