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

export type ControllerRole = 'MASTER' | 'NODE'

export interface ControllerStatus {
  ok: boolean
  ssr?: 0 | 1 | null
  pulse_active?: boolean | null
  watchdog_ms?: number | null
  uptime_ms?: number | null
  fault?: string | null
  error?: string | null
  role?: ControllerRole | string | null
  device_id?: number | null
  target?: number | null
  rssi?: number | null
  hops?: number | null
  action?: 'PENDING' | 'ACK' | 'TIMEOUT' | string | null
  msg_id?: number | null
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
  device_id: string | null
}

export interface Room {
  device_id: string
  device_name: string
  desired_ssr: number
  reported_ssr: 0 | 1 | null
  rssi: number | null
  hops: number | null
  online: boolean
  last_seen_utc: string | null
}

export interface ProvisionRequest {
  role: ControllerRole
  device_id: string
  motel_id: number
  channel: number
  network_key: string
}

export interface ControllerListeners {
  status: (status: ControllerStatus) => void
  connection: (state: ConnectionState) => void
  fault: (fault: string) => void
  rooms: (rooms: Room[]) => void
  nodesError: (error: string) => void
}

export const controllerApi = {
  listPorts: () => invoke<PortCandidate[]>('list_ports'),
  connect: (port: string | null) => invoke<ConnectionState>('connect_port', { port }),
  disconnect: () => invoke<ConnectionState>('disconnect_port'),
  getStatus: () => invoke<ControllerStatus>('get_status'),
  setState: (state: boolean) => invoke<void>('set_state', { state }),
  startPulse: (ms: number) => invoke<void>('start_pulse', { ms }),
  setWatchdog: (ms: number) => invoke<void>('set_watchdog', { ms }),
  getStatusInterval: () => invoke<number>('get_status_interval'),
  setStatusInterval: (ms: number) => invoke<void>('set_status_interval', { ms }),
  listEvents: (limit = 100) => invoke<ControllerEvent[]>('list_events', { limit }),
  listSettings: () => invoke<Array<[string, string]>>('list_settings'),
  listRooms: () => invoke<Room[]>('list_rooms'),
  renameRoom: (target: number, deviceName: string) => invoke<void>('rename_room', { target, deviceName }),
  getTargetStatus: (target: number) => invoke<void>('get_target_status', { target }),
  setTargetState: (target: number, state: boolean) => invoke<void>('set_target_state', { target, state }),
  startTargetPulse: (target: number, ms: number) => invoke<void>('start_target_pulse', { target, ms }),
  setTargetWatchdog: (target: number, ms: number) => invoke<void>('set_target_watchdog', { target, ms }),
  provisionUsb: (request: ProvisionRequest) => invoke<void>('provision_usb', { ...request }),
  refreshNodes: () => invoke<Room[]>('refresh_nodes'),
  subscribe(listeners: ControllerListeners): Promise<UnlistenFn> {
    let cancelled = false
    const registrations = [
      listen<ControllerStatus>('controller-status', (event) => listeners.status(event.payload)),
      listen<ConnectionState>('connection-state', (event) => listeners.connection(event.payload)),
      listen<string>('controller-fault', (event) => listeners.fault(event.payload)),
      listen<Room[]>('controller-rooms', (event) => listeners.rooms(event.payload)),
      listen<string>('controller-nodes-error', (event) => listeners.nodesError(event.payload)),
    ]
    return Promise.all(registrations).then((unlisteners) => {
      if (cancelled) unlisteners.forEach((unlisten) => unlisten())
      return () => {
        cancelled = true
        unlisteners.forEach((unlisten) => unlisten())
      }
    })
  },
}

export function errorMessage(error: unknown): string {
  if (error instanceof Error) return error.message
  if (typeof error === 'string') return error
  return 'Unexpected controller error'
}
