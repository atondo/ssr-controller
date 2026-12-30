import { memo, useCallback, useEffect, useMemo, useState, type FormEvent } from 'react'
import { AlertTriangle, Cable, CirclePower, Clock3, Database, KeyRound, Radio, RefreshCw, TimerReset, Unplug, Wifi } from 'lucide-react'
import { controllerApi, errorMessage, type ConnectionState, type ControllerEvent, type ControllerRole, type ControllerStatus, type PortCandidate, type Room } from './api'
import { Badge } from './components/ui/badge'
import { Button } from './components/ui/button'
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from './components/ui/card'
import { Dialog, DialogClose, DialogContent, DialogDescription, DialogTitle, DialogTrigger } from './components/ui/dialog'
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from './components/ui/select'
import { Switch } from './components/ui/switch'
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from './components/ui/table'

const WATCHDOGS = [
  { label: 'Off', value: 0 },
  { label: '5 s', value: 5000 },
  { label: '15 s', value: 15000 },
  { label: '30 s', value: 30000 },
]

const initialConnection: ConnectionState = { phase: 'manually_disconnected', port: null, error: null }
const eventTimeFormatter = new Intl.DateTimeFormat()

function phaseLabel(phase: ConnectionState['phase']) {
  return phase.replace('_', ' ')
}

function formatUptime(ms: number) {
  const seconds = Math.floor(ms / 1000)
  return `${Math.floor(seconds / 3600)}h ${Math.floor((seconds % 3600) / 60)}m ${seconds % 60}s`
}

function eventDetail(event: ControllerEvent) {
  return event.fault ?? (event.pulse_ms != null ? `${event.pulse_ms} ms pulse` : event.watchdog_ms != null ? `${event.watchdog_ms} ms watchdog` : event.state != null ? `state ${event.state}` : '—')
}

function roomName(room: Room) {
  return room.device_name === room.device_id || !room.device_name ? `Hab ${room.device_id}` : room.device_name
}

function signalLabel(rssi: number | null) {
  if (rssi == null) return 'Unknown signal'
  if (rssi >= -65) return 'Strong signal'
  if (rssi >= -80) return 'Good signal'
  return 'Weak signal'
}

function randomNetworkKey() {
  const bytes = crypto.getRandomValues(new Uint8Array(32))
  return Array.from(bytes, (byte) => byte.toString(16).padStart(2, '0')).join('')
}

type RoomCardProps = {
  room: Room
  connected: boolean
  controlsDisabled: boolean
  pending?: string
  roomDraft?: string
  roomPulse: string
  roomWatchdog: string
  onDraftChange: (deviceId: string, value: string) => void
  onPulseChange: (deviceId: string, value: string) => void
  onWatchdogChange: (target: number, deviceId: string, value: string) => void
  onSaveName: (room: Room) => void
  onAction: (target: number, action: string, command: () => Promise<unknown>) => void
  onStatus: (target: number) => void
}

const RoomCard = memo(function RoomCard({ room, connected, controlsDisabled, pending, roomDraft, roomPulse, roomWatchdog, onDraftChange, onPulseChange, onWatchdogChange, onSaveName, onAction, onStatus }: RoomCardProps) {
  const target = Number(room.device_id)
  const roomDisabled = !connected || !room.online || pending != null
  const current = room.reported_ssr ?? room.desired_ssr
  const syncing = room.reported_ssr != null && room.desired_ssr !== room.reported_ssr

  return <Card>
    <CardHeader><CardTitle className="flex items-center justify-between gap-2"><span>{roomName(room)}</span><span className="flex gap-2">{syncing && <Badge variant="warning">Sincronizando...</Badge>}<Badge variant={room.online ? 'success' : 'default'}>{room.online ? 'Online' : 'Offline'}</Badge></span></CardTitle><CardDescription>Device {room.device_id}</CardDescription></CardHeader>
    <CardContent className="space-y-4">
      <form className="flex gap-2" onSubmit={(event) => { event.preventDefault(); onSaveName(room) }}><input aria-label={`Room name for ${room.device_id}`} value={roomDraft ?? roomName(room)} onChange={(event) => onDraftChange(room.device_id, event.target.value)} className="h-10 min-w-0 flex-1 rounded-md border border-slate-700 bg-slate-950 px-3 text-sm" /><Button type="submit" variant="outline" disabled={controlsDisabled}>Save</Button></form>
      <div className="flex items-center justify-between"><div><p className="font-medium">Power</p><p className="text-xs text-slate-400">Current state: {current === 1 ? 'ON' : 'OFF'}</p></div><Switch aria-label={`Toggle room ${roomName(room)}`} data-connected={String(connected)} data-online={String(Boolean(room.online))} data-pending={String(pending != null)} checked={current === 1} disabled={roomDisabled} onCheckedChange={(checked) => onAction(target, 'Pending', () => controllerApi.setTargetState(target, checked))} /></div>
      <div className="flex items-center gap-2 text-xs text-slate-400"><Wifi className="size-4" /><span>{room.rssi != null ? `${room.rssi} dBm` : '— dBm'} · {signalLabel(room.rssi)} · {room.hops ?? 0} hops</span></div>
      {pending && <p className="rounded bg-amber-500/10 p-2 text-xs text-amber-300">Pending — awaiting mesh response or timeout.</p>}
      <Select value={roomWatchdog} onValueChange={(value) => onWatchdogChange(target, room.device_id, value)} disabled={roomDisabled}><SelectTrigger aria-label={`Watchdog for room ${roomName(room)}`}><SelectValue /></SelectTrigger><SelectContent>{WATCHDOGS.map((option) => <SelectItem key={option.value} value={String(option.value)}>{option.label} watchdog</SelectItem>)}</SelectContent></Select>
      <div className="flex gap-2"><input aria-label={`Pulse for room ${roomName(room)}`} type="number" min={1} max={600000} value={roomPulse} onChange={(event) => onPulseChange(room.device_id, event.target.value)} className="h-10 min-w-0 flex-1 rounded-md border border-slate-700 bg-slate-950 px-3 text-sm" disabled={roomDisabled} /><Button variant="outline" disabled={roomDisabled || !Number.isInteger(Number(roomPulse)) || Number(roomPulse) < 1 || Number(roomPulse) > 600000} onClick={() => onAction(target, 'Pending', () => controllerApi.startTargetPulse(target, Number(roomPulse)))}>Pulse</Button></div>
      <Button className="w-full" variant="ghost" disabled={!room.online || controlsDisabled} onClick={() => onStatus(target)}>Request status</Button>
      {room.last_seen_utc && <p className="text-xs text-slate-500">Last seen {new Date(room.last_seen_utc).toLocaleString()}</p>}
    </CardContent>
  </Card>
})

export default function App() {
  const [ports, setPorts] = useState<PortCandidate[]>([])
  const [selectedPort, setSelectedPort] = useState('auto')
  const [connection, setConnection] = useState<ConnectionState>(initialConnection)
  const [status, setStatus] = useState<ControllerStatus | null>(null)
  const [events, setEvents] = useState<ControllerEvent[]>([])
  const [rooms, setRooms] = useState<Room[]>([])
  const [watchdog, setWatchdog] = useState('0')
  const [statusInterval, setStatusInterval] = useState('5000')
  const [pulseMs, setPulseMs] = useState('1000')
  const [roomPulseMs, setRoomPulseMs] = useState<Record<string, string>>({})
  const [roomWatchdogs, setRoomWatchdogs] = useState<Record<string, string>>({})
  const [roomDrafts, setRoomDrafts] = useState<Record<string, string>>({})
  const [roomSearch, setRoomSearch] = useState('')
  const [roomFilter, setRoomFilter] = useState<'all' | 'online' | 'offline' | 'syncing'>('all')
  const [pendingTargets, setPendingTargets] = useState<Record<number, string>>({})
  const [role, setRole] = useState<ControllerRole | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState<string | null>(null)
  const [provisionRole, setProvisionRole] = useState<ControllerRole>('MASTER')
  const [provision, setProvision] = useState({ deviceId: '1', motelId: '1', channel: '1', networkKey: '' })
  const connected = connection.phase === 'connected'
  const master = role === 'MASTER'
  const pulseActive = status?.pulse_active ?? false
  const controlsDisabled = !connected || busy !== null

  const refreshEvents = useCallback(async () => {
    setEvents(await controllerApi.listEvents(50))
  }, [])

  const refreshRooms = useCallback(async () => {
    const next = await controllerApi.listRooms()
    setRooms(next)
  }, [])

  const loadPorts = async () => {
    try {
      setBusy('ports')
      setError(null)
      const available = await controllerApi.listPorts()
      setPorts(available)
      if (available.length && selectedPort !== 'auto' && !available.some((port) => port.name === selectedPort)) setSelectedPort('auto')
    } catch (caught) {
      setError(errorMessage(caught))
    } finally {
      setBusy(null)
    }
  }

  useEffect(() => {
    let cancelled = false
    let unsubscribe: (() => void) | undefined

    controllerApi.subscribe({
      status: (next) => {
        if (cancelled) return
        setStatus(next)
        if (next.role === 'MASTER' || next.role === 'NODE') setRole(next.role)
        if (next.watchdog_ms != null) setWatchdog(String(next.watchdog_ms))
        if (next.target != null && (next.action === 'PENDING' || next.action === 'ACK' || next.action === 'TIMEOUT')) {
          setPendingTargets((current) => {
            const copy = { ...current }
            if (next.action === 'PENDING') copy[next.target!] = 'Pending'
            else {
              delete copy[next.target!]
            }
            return copy
          })
          if (next.action === 'ACK' || next.action === 'TIMEOUT') void refreshRooms().catch((caught) => setError(errorMessage(caught)))
        }
        if (!next.ok && next.error) setError(next.error)
        void refreshEvents().catch((caught) => setError(errorMessage(caught)))
      },
      connection: (next) => {
        if (cancelled) return
        setConnection(next)
        if (next.phase !== 'connected') {
          setStatus(null)
          setRole(null)
          setRooms([])
          setPendingTargets({})
        } else {
          void controllerApi.getStatus().then((current) => {
            if (cancelled) return
            setStatus(current)
            if (current.role === 'MASTER' || current.role === 'NODE') setRole(current.role)
          }).catch(() => undefined)
        }
        void refreshEvents().catch((caught) => setError(errorMessage(caught)))
      },
      fault: (fault) => !cancelled && setError(`Firmware fault: ${fault}`),
      rooms: (next) => !cancelled && setRooms(next),
      nodesError: (message) => !cancelled && setError(message),
    }).then((stop) => {
      if (!cancelled) unsubscribe = stop
      else stop()
    }).catch((caught) => {
      if (cancelled) return
      console.error('Controller subscription failed:', caught)
      setError(errorMessage(caught))
    })

    void Promise.all([controllerApi.listPorts(), controllerApi.listEvents(50), controllerApi.listSettings(), controllerApi.listRooms(), controllerApi.getStatusInterval()])
      .then(([availablePorts, recentEvents, settings, savedRooms, savedInterval]) => {
        if (cancelled) return
        setPorts(availablePorts)
        setEvents(recentEvents)
        setRooms(savedRooms)
        setStatusInterval(String(savedInterval))
        const preference = settings.find(([key]) => key === 'watchdog_preference')?.[1]
        if (preference) setWatchdog(preference)
      })
      .catch((caught) => !cancelled && setError(errorMessage(caught)))

    return () => {
      cancelled = true
      unsubscribe?.()
    }
  }, [])

  const run = useCallback(async (name: string, action: () => Promise<unknown>, refresh = true) => {
    try {
      setBusy(name)
      setError(null)
      await action()
      if (refresh) await refreshEvents()
    } catch (caught) {
      setError(errorMessage(caught))
    } finally {
      setBusy(null)
    }
  }, [refreshEvents])

  const connect = () => run('connect', async () => {
    const next = await controllerApi.connect(selectedPort === 'auto' ? null : selectedPort)
    setConnection((current) => next.phase === 'connecting' && current.phase === 'connected' && (next.port == null || current.port === next.port) ? current : next)
  })

  const disconnect = () => run('disconnect', async () => {
    const next = await controllerApi.disconnect()
    setConnection(next)
    setStatus(null)
    setRole(null)
  })

  const changeWatchdog = (value: string) => {
    setWatchdog(value)
    void run('watchdog', () => controllerApi.setWatchdog(Number(value)))
  }

  const changeStatusInterval = (value: string) => {
    setStatusInterval(value)
    void run('status-interval', async () => {
      await controllerApi.setStatusInterval(Number(value))
      setError(`Status interval set to ${Number(value) / 1000} seconds.`)
    }, false)
  }

  const submitPulse = (event: FormEvent) => {
    event.preventDefault()
    const ms = Number(pulseMs)
    if (!Number.isInteger(ms) || ms < 1 || ms > 600_000) {
      setError('Pulse duration must be an integer from 1 to 600000 ms.')
      return
    }
    void run('pulse', () => controllerApi.startPulse(ms))
  }

  const provisionUsb = () => {
    const deviceId = Number(provision.deviceId)
    const motelId = Number(provision.motelId)
    const channel = Number(provision.channel)
    if (!Number.isInteger(deviceId) || deviceId < 1 || deviceId > 0x7fffffff) return setError('Device ID must be an integer from 1 to 2147483647.')
    if (!Number.isInteger(motelId) || motelId < 1 || motelId > 0x7fffffff) return setError('Motel ID must be an integer from 1 to 2147483647.')
    if (!Number.isInteger(channel) || channel < 1 || channel > 14) return setError('Channel must be an integer from 1 to 14.')
    if (!/^[0-9a-fA-F]{64}$/.test(provision.networkKey)) return setError('Network key must contain exactly 64 hexadecimal characters.')
    void run('provision', async () => {
      await controllerApi.provisionUsb({ role: provisionRole, device_id: provision.deviceId, motel_id: motelId, channel, network_key: provision.networkKey })
      setError('Provision command sent. Confirm NODE_INFO and reboot the ESP32 before use.')
    }, false)
  }

  const roomAction = useCallback((target: number, action: string, command: () => Promise<unknown>) => {
    setPendingTargets((current) => ({ ...current, [target]: action }))
    void run(`${action}-${target}`, async () => {
      try {
        await command()
      } catch (caught) {
        setPendingTargets((current) => {
          const copy = { ...current }
          delete copy[target]
          return copy
        })
        throw caught
      }
    }, true)
  }, [run])

  const saveRoomName = useCallback((room: Room) => {
    const deviceName = (roomDrafts[room.device_id] ?? roomName(room)).trim()
    if (!deviceName) return setError('Room name cannot be empty.')
    void run(`rename-${room.device_id}`, async () => {
      await controllerApi.renameRoom(Number(room.device_id), deviceName)
      await refreshRooms()
    })
  }, [refreshRooms, roomDrafts, run])

  const connectionVariant = connected ? 'success' : connection.phase === 'backoff' || connection.error ? 'warning' : 'default'
  const outputVariant = status?.ssr === 1 ? 'success' : 'default'
  const roomsById = useMemo(() => new Map(rooms.map((room) => [room.device_id, room])), [rooms])
  const filteredRooms = useMemo(() => {
    const query = roomSearch.trim().toLocaleLowerCase()
    return rooms.filter((room) => {
      const matchesSearch = !query || room.device_name.toLocaleLowerCase().includes(query) || room.device_id.toLocaleLowerCase().includes(query)
      const syncing = room.reported_ssr != null && room.desired_ssr !== room.reported_ssr
      const matchesFilter = roomFilter === 'all'
        || roomFilter === 'online' && room.online
        || roomFilter === 'offline' && !room.online
        || roomFilter === 'syncing' && syncing
      return matchesSearch && matchesFilter
    })
  }, [roomFilter, roomSearch, rooms])
  const changeRoomDraft = useCallback((deviceId: string, value: string) => setRoomDrafts((current) => ({ ...current, [deviceId]: value })), [])
  const changeRoomPulse = useCallback((deviceId: string, value: string) => setRoomPulseMs((current) => ({ ...current, [deviceId]: value })), [])
  const changeRoomWatchdog = useCallback((target: number, deviceId: string, value: string) => {
    setRoomWatchdogs((current) => ({ ...current, [deviceId]: value }))
    roomAction(target, 'Pending', () => controllerApi.setTargetWatchdog(target, Number(value)))
  }, [roomAction])
  const requestRoomStatus = useCallback((id: number) => {
    void run(`status-${id}`, () => controllerApi.getTargetStatus(id))
  }, [run])

  return (
    <main className="min-h-screen bg-slate-950 text-slate-100">
      <div className="mx-auto max-w-6xl space-y-5 p-6">
        <header className="flex flex-wrap items-end justify-between gap-4">
          <div>
            <p className="text-xs font-semibold uppercase tracking-[0.3em] text-amber-400">Local hardware control</p>
            <h1 className="mt-1 text-3xl font-bold tracking-tight">SSR Controller</h1>
          </div>
          <div className="flex items-center gap-2"><Badge>{role ? `${role} mode` : 'Role unknown'}</Badge><Badge variant={connectionVariant}>{phaseLabel(connection.phase)}{connection.port ? ` · ${connection.port}` : ''}</Badge></div>
        </header>

        {error && (
          <div role="alert" className="flex items-start justify-between gap-3 rounded-lg border border-red-500/30 bg-red-500/10 p-4 text-sm text-red-200">
            <span className="flex gap-2"><AlertTriangle className="mt-0.5 size-4 shrink-0" />{error}</span>
            <button className="text-red-300 hover:text-white" onClick={() => setError(null)} aria-label="Dismiss error">×</button>
          </div>
        )}

        <div className="grid gap-5 lg:grid-cols-3">
          <Card>
            <CardHeader><CardTitle className="flex items-center gap-2"><Cable className="size-4 text-amber-400" />Connection</CardTitle><CardDescription>Native USB-CDC at 115200 baud.</CardDescription></CardHeader>
            <CardContent className="space-y-3">
              <Select value={selectedPort} onValueChange={setSelectedPort} disabled={connected || busy !== null}>
                <SelectTrigger aria-label="Serial port"><SelectValue placeholder="Select serial port" /></SelectTrigger>
                <SelectContent>
                  <SelectItem value="auto">Auto-rank ports</SelectItem>
                  {ports.map((port) => <SelectItem key={port.name} value={port.name}>{port.name}{port.serial_number ? ` · ${port.serial_number}` : ''}</SelectItem>)}
                </SelectContent>
              </Select>
              <div className="grid grid-cols-2 gap-2">
                <Button onClick={connect} disabled={connected || busy !== null}><CirclePower className="size-4" />{busy === 'connect' ? 'Connecting' : 'Connect'}</Button>
                <Button variant="outline" onClick={disconnect} disabled={!connected && connection.phase !== 'connecting' && connection.phase !== 'backoff' || busy !== null}><Unplug className="size-4" />Disconnect</Button>
              </div>
              <Button variant="ghost" className="w-full" onClick={() => void loadPorts()} disabled={connected || busy !== null}><RefreshCw className={`size-4 ${busy === 'ports' ? 'animate-spin' : ''}`} />Refresh ports</Button>
              <Dialog>
                <DialogTrigger asChild><Button variant="outline" className="w-full" disabled={!connected || busy !== null}><Radio className="size-4" />Provision USB device</Button></DialogTrigger>
                <DialogContent>
                  <DialogTitle>Provision ESP32 role</DialogTitle>
                  <DialogDescription>Store identity and mesh credentials over USB. The network key stays out of logs and event display.</DialogDescription>
                  <div className="mt-4 space-y-3">
                    <Select value={provisionRole} onValueChange={(value) => setProvisionRole(value as ControllerRole)}><SelectTrigger aria-label="Provision role"><SelectValue /></SelectTrigger><SelectContent><SelectItem value="MASTER">MASTER</SelectItem><SelectItem value="NODE">NODE</SelectItem></SelectContent></Select>
                    <label className="block text-sm">Device ID<input aria-label="Device ID" type="number" min={1} max={2147483647} value={provision.deviceId} onChange={(event) => setProvision({ ...provision, deviceId: event.target.value })} className="mt-1 h-10 w-full rounded-md border border-slate-700 bg-slate-950 px-3" /></label>
                    <label className="block text-sm">Motel ID<input aria-label="Motel ID" type="number" min={1} max={2147483647} value={provision.motelId} onChange={(event) => setProvision({ ...provision, motelId: event.target.value })} className="mt-1 h-10 w-full rounded-md border border-slate-700 bg-slate-950 px-3" /></label>
                    <label className="block text-sm">Channel<input aria-label="Channel" type="number" min={1} max={14} value={provision.channel} onChange={(event) => setProvision({ ...provision, channel: event.target.value })} className="mt-1 h-10 w-full rounded-md border border-slate-700 bg-slate-950 px-3" /></label>
                    <label className="block text-sm">Network key<input aria-label="Network key" type="password" autoComplete="new-password" value={provision.networkKey} onChange={(event) => setProvision({ ...provision, networkKey: event.target.value })} className="mt-1 h-10 w-full rounded-md border border-slate-700 bg-slate-950 px-3 font-mono" /></label>
                    <Button variant="outline" className="w-full" onClick={() => setProvision({ ...provision, networkKey: randomNetworkKey() })}><KeyRound className="size-4" />Generate random key</Button>
                  </div>
                  <div className="mt-5 flex justify-end gap-2"><DialogClose asChild><Button variant="outline">Cancel</Button></DialogClose><DialogClose asChild><Button onClick={provisionUsb}>Provision</Button></DialogClose></div>
                  <p className="mt-3 text-xs text-amber-300">After reboot, reconnect and confirm the NODE_INFO role.</p>
                </DialogContent>
              </Dialog>
            </CardContent>
          </Card>

          <Card>
            <CardHeader><CardTitle className="flex items-center gap-2"><CirclePower className="size-4 text-amber-400" />Live status</CardTitle><CardDescription>{master ? 'MASTER gateway and USB target status.' : 'Firmware-authoritative relay state.'}</CardDescription></CardHeader>
            <CardContent className="space-y-4">
              <div className="flex items-center justify-between"><span>SSR output</span><Badge variant={outputVariant}>{status?.ssr === 1 ? 'ON' : 'OFF'}</Badge></div>
              <div className="flex items-center justify-between"><span>Pulse</span><Badge variant={pulseActive ? 'warning' : 'default'}>{pulseActive ? 'Active' : 'Idle'}</Badge></div>
              <div className="flex items-center justify-between"><span>Watchdog</span><span className="text-sm text-slate-300">{status?.watchdog_ms ?? 0} ms</span></div>
              <div className="flex items-center justify-between"><span>Uptime</span><span className="font-mono text-xs text-slate-300">{status?.uptime_ms != null ? formatUptime(status.uptime_ms) : '—'}</span></div>
              <div className="rounded-md border border-slate-800 bg-slate-950 p-3 text-xs text-slate-400">{status?.fault || 'No firmware fault reported.'}</div>
            </CardContent>
          </Card>

          {!master && <Card>
            <CardHeader><CardTitle className="flex items-center gap-2"><TimerReset className="size-4 text-amber-400" />Output control</CardTitle><CardDescription>USB-local controls preserve the v1 flow.</CardDescription></CardHeader>
            <CardContent className="space-y-5">
              <div className="flex items-center justify-between rounded-lg bg-slate-950 p-4">
                <div><p className="font-medium">Power</p><p className="text-xs text-slate-400">Direct safe state control</p></div>
                <Switch aria-label="Toggle SSR output" checked={status?.ssr === 1} disabled={controlsDisabled || pulseActive} onCheckedChange={(checked) => void run('state', () => controllerApi.setState(checked))} />
              </div>
              <div className="space-y-2">
                <label className="text-sm font-medium">Host watchdog</label>
                <Select value={watchdog} onValueChange={changeWatchdog} disabled={controlsDisabled || pulseActive}>
                  <SelectTrigger aria-label="Watchdog"><SelectValue /></SelectTrigger>
                  <SelectContent>{WATCHDOGS.map((option) => <SelectItem key={option.value} value={String(option.value)}>{option.label}</SelectItem>)}</SelectContent>
                </Select>
              </div>
              <form className="space-y-2" onSubmit={submitPulse}>
                <label htmlFor="pulse-ms" className="text-sm font-medium">Timed pulse</label>
                <div className="flex gap-2">
                  <input id="pulse-ms" type="number" min={1} max={600000} value={pulseMs} onChange={(event) => setPulseMs(event.target.value)} className="h-10 min-w-0 flex-1 rounded-md border border-slate-700 bg-slate-950 px-3 text-sm" disabled={controlsDisabled || pulseActive} />
                  <span className="self-center text-xs text-slate-400">ms</span>
                </div>
                <Dialog>
                  <DialogTrigger asChild><Button className="w-full" disabled={controlsDisabled || pulseActive}><Clock3 className="size-4" />{pulseActive ? 'Pulse active' : 'Start pulse'}</Button></DialogTrigger>
                  <DialogContent>
                    <DialogTitle>Start timed pulse?</DialogTitle>
                    <DialogDescription>The ESP32 will turn the SSR on for {pulseMs} ms, then turn it off automatically.</DialogDescription>
                    <div className="mt-5 flex justify-end gap-2"><DialogClose asChild><Button variant="outline">Cancel</Button></DialogClose><DialogClose asChild><Button onClick={() => void run('pulse', () => controllerApi.startPulse(Number(pulseMs)))} disabled={Number(pulseMs) < 1 || Number(pulseMs) > 600000 || !Number.isInteger(Number(pulseMs))}>Confirm pulse</Button></DialogClose></div>
                  </DialogContent>
                </Dialog>
              </form>
            </CardContent>
          </Card>}
        </div>

        {master && <section className="space-y-3" aria-label="Rooms">
          <div className="flex flex-wrap items-end justify-between gap-3">
            <div><h2 className="text-xl font-semibold">Rooms</h2><p className="text-sm text-slate-400">MASTER mesh targets and last observations.</p></div>
            <div className="flex items-end gap-2">
              <label className="space-y-1 text-xs text-slate-400">Status interval
                <Select value={statusInterval} onValueChange={changeStatusInterval} disabled={controlsDisabled}>
                  <SelectTrigger aria-label="Status interval" className="min-w-36"><SelectValue /></SelectTrigger>
                  <SelectContent>{[2, 5, 10, 30, 60].map((seconds) => <SelectItem key={seconds} value={String(seconds * 1000)}>{seconds} seconds</SelectItem>)}</SelectContent>
                </Select>
              </label>
              <Button variant="outline" onClick={() => void run('refresh-nodes', async () => setRooms(await controllerApi.refreshNodes()))} disabled={controlsDisabled}><RefreshCw className="size-4" />Resync nodes</Button>
            </div>
          </div>
          <div className="flex flex-wrap items-center gap-2 rounded-lg border border-slate-800 bg-slate-900/50 p-2">
            <input type="search" aria-label="Search rooms" placeholder="Buscar nombre o ID" value={roomSearch} onChange={(event) => setRoomSearch(event.target.value)} className="h-8 min-w-48 flex-1 rounded-md border border-slate-700 bg-slate-950 px-3 text-sm" />
            {([['all', 'Todas'], ['online', 'Online'], ['offline', 'Offline'], ['syncing', 'Sincronizando']] as const).map(([value, label]) => <Button key={value} size="sm" variant={roomFilter === value ? 'default' : 'outline'} aria-pressed={roomFilter === value} onClick={() => setRoomFilter(value)}>{label}</Button>)}
          </div>
          {rooms.length === 0 && <Card><CardContent className="py-8 text-center text-slate-500">No mesh rooms known. Run Resync nodes.</CardContent></Card>}
          {rooms.length > 0 && filteredRooms.length === 0 && <Card><CardContent className="py-8 text-center text-slate-500">No rooms match this search or filter.</CardContent></Card>}
          <div className="grid gap-4 md:grid-cols-2 xl:grid-cols-3">{filteredRooms.map((room) => {
            const target = Number(room.device_id)
            return <RoomCard
              key={room.device_id}
              room={room}
              connected={connected}
              controlsDisabled={controlsDisabled}
              pending={pendingTargets[target]}
              roomDraft={roomDrafts[room.device_id]}
              roomPulse={roomPulseMs[room.device_id] ?? '1000'}
              roomWatchdog={roomWatchdogs[room.device_id] ?? '0'}
              onDraftChange={changeRoomDraft}
              onPulseChange={changeRoomPulse}
              onWatchdogChange={changeRoomWatchdog}
              onSaveName={saveRoomName}
              onAction={roomAction}
              onStatus={requestRoomStatus}
            />
          })}</div>
        </section>}

        <Card>
          <CardHeader className="flex flex-row items-start justify-between gap-4">
            <div><CardTitle className="flex items-center gap-2"><Database className="size-4 text-amber-400" />Event log</CardTitle><CardDescription>Recent local SQLite events. Refresh occurs after events and commands.</CardDescription></div>
            <Button size="sm" variant="outline" onClick={() => void refreshEvents().catch((caught) => setError(errorMessage(caught)))}><RefreshCw className="size-4" />Refresh</Button>
          </CardHeader>
          <div className="max-h-72 overflow-auto">
            <Table>
              <TableHeader><TableRow><TableHead>Time</TableHead><TableHead>Source</TableHead><TableHead>Room / device</TableHead><TableHead>Action</TableHead><TableHead>Detail</TableHead></TableRow></TableHeader>
              <TableBody>
                {events.length ? events.map((event) => <TableRow key={event.id}><TableCell className="whitespace-nowrap font-mono text-xs">{eventTimeFormatter.format(new Date(event.ts_utc))}</TableCell><TableCell>{event.source}</TableCell><TableCell>{event.device_id ? (roomsById.get(event.device_id)?.device_name || `Hab ${event.device_id}`) : 'Local'}</TableCell><TableCell><Badge>{event.action}</Badge></TableCell><TableCell className="max-w-sm truncate" title={event.raw_json && !event.raw_json.includes('network_key') ? event.raw_json : undefined}>{eventDetail(event)}</TableCell></TableRow>) : <TableRow><TableCell colSpan={5} className="py-8 text-center text-slate-500">No local events yet.</TableCell></TableRow>}
              </TableBody>
            </Table>
          </div>
        </Card>
      </div>
    </main>
  )
}
