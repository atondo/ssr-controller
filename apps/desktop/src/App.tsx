import { useEffect, useState, type FormEvent } from 'react'
import { AlertTriangle, Cable, CirclePower, Clock3, Database, RefreshCw, TimerReset, Unplug } from 'lucide-react'
import { controllerApi, errorMessage, type ConnectionState, type ControllerEvent, type ControllerStatus, type PortCandidate } from './api'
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

export default function App() {
  const [ports, setPorts] = useState<PortCandidate[]>([])
  const [selectedPort, setSelectedPort] = useState('auto')
  const [connection, setConnection] = useState<ConnectionState>(initialConnection)
  const [status, setStatus] = useState<ControllerStatus | null>(null)
  const [events, setEvents] = useState<ControllerEvent[]>([])
  const [watchdog, setWatchdog] = useState('0')
  const [pulseMs, setPulseMs] = useState('1000')
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState<string | null>(null)

  const connected = connection.phase === 'connected'
  const pulseActive = status?.pulse_active ?? false
  const controlsDisabled = !connected || busy !== null

  const refreshEvents = async () => {
    setEvents(await controllerApi.listEvents(50))
  }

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
    let active = true
    let unsubscribe: (() => void) | undefined

    controllerApi.subscribe({
      status: (next) => {
        if (!active) return
        setStatus(next)
        setWatchdog(String(next.watchdog_ms))
        if (!next.ok && next.error) setError(next.error)
        void refreshEvents().catch((caught) => setError(errorMessage(caught)))
      },
      connection: (next) => {
        if (!active) return
        setConnection(next)
        if (next.phase !== 'connected') setStatus(null)
        void refreshEvents().catch((caught) => setError(errorMessage(caught)))
      },
      fault: (fault) => active && setError(`Firmware fault: ${fault}`),
    }).then((stop) => {
      if (active) unsubscribe = stop
      else stop()
    }).catch((caught) => active && setError(errorMessage(caught)))

    void Promise.all([controllerApi.listPorts(), controllerApi.listEvents(50), controllerApi.listSettings()])
      .then(([availablePorts, recentEvents, settings]) => {
        if (!active) return
        setPorts(availablePorts)
        setEvents(recentEvents)
        const preference = settings.find(([key]) => key === 'watchdog_preference')?.[1]
        if (preference) setWatchdog(preference)
      })
      .catch((caught) => active && setError(errorMessage(caught)))

    return () => {
      active = false
      unsubscribe?.()
    }
  }, [])

  const run = async (name: string, action: () => Promise<unknown>) => {
    try {
      setBusy(name)
      setError(null)
      await action()
      await refreshEvents()
    } catch (caught) {
      setError(errorMessage(caught))
    } finally {
      setBusy(null)
    }
  }

  const connect = () => run('connect', async () => {
    const next = await controllerApi.connect(selectedPort === 'auto' ? null : selectedPort)
    setConnection(next)
  })

  const disconnect = () => run('disconnect', async () => {
    const next = await controllerApi.disconnect()
    setConnection(next)
    setStatus(null)
  })

  const changeWatchdog = (value: string) => {
    setWatchdog(value)
    void run('watchdog', () => controllerApi.setWatchdog(Number(value)))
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

  const connectionVariant = connected ? 'success' : connection.phase === 'backoff' || connection.error ? 'warning' : 'default'
  const outputVariant = status?.ssr === 1 ? 'success' : 'default'

  return (
    <main className="min-h-screen bg-slate-950 text-slate-100">
      <div className="mx-auto max-w-6xl space-y-5 p-6">
        <header className="flex flex-wrap items-end justify-between gap-4">
          <div>
            <p className="text-xs font-semibold uppercase tracking-[0.3em] text-amber-400">Local hardware control</p>
            <h1 className="mt-1 text-3xl font-bold tracking-tight">SSR Controller</h1>
          </div>
          <Badge variant={connectionVariant}>{phaseLabel(connection.phase)}{connection.port ? ` · ${connection.port}` : ''}</Badge>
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
            </CardContent>
          </Card>

          <Card>
            <CardHeader><CardTitle className="flex items-center gap-2"><CirclePower className="size-4 text-amber-400" />Live status</CardTitle><CardDescription>Firmware-authoritative relay state.</CardDescription></CardHeader>
            <CardContent className="space-y-4">
              <div className="flex items-center justify-between"><span>SSR output</span><Badge variant={outputVariant}>{status?.ssr === 1 ? 'ON' : 'OFF'}</Badge></div>
              <div className="flex items-center justify-between"><span>Pulse</span><Badge variant={pulseActive ? 'warning' : 'default'}>{pulseActive ? 'Active' : 'Idle'}</Badge></div>
              <div className="flex items-center justify-between"><span>Watchdog</span><span className="text-sm text-slate-300">{status?.watchdog_ms ?? 0} ms</span></div>
              <div className="flex items-center justify-between"><span>Uptime</span><span className="font-mono text-xs text-slate-300">{status ? formatUptime(status.uptime_ms) : '—'}</span></div>
              <div className="rounded-md border border-slate-800 bg-slate-950 p-3 text-xs text-slate-400">{status?.fault || 'No firmware fault reported.'}</div>
            </CardContent>
          </Card>

          <Card>
            <CardHeader><CardTitle className="flex items-center gap-2"><TimerReset className="size-4 text-amber-400" />Output control</CardTitle><CardDescription>Changes apply only while connected.</CardDescription></CardHeader>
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
          </Card>
        </div>

        <Card>
          <CardHeader className="flex flex-row items-start justify-between gap-4">
            <div><CardTitle className="flex items-center gap-2"><Database className="size-4 text-amber-400" />Event log</CardTitle><CardDescription>Recent local SQLite events. Refresh occurs after events and commands.</CardDescription></div>
            <Button size="sm" variant="outline" onClick={() => void refreshEvents().catch((caught) => setError(errorMessage(caught)))}><RefreshCw className="size-4" />Refresh</Button>
          </CardHeader>
          <div className="max-h-72 overflow-auto">
            <Table>
              <TableHeader><TableRow><TableHead>Time</TableHead><TableHead>Source</TableHead><TableHead>Action</TableHead><TableHead>Detail</TableHead></TableRow></TableHeader>
              <TableBody>
                {events.length ? events.map((event) => <TableRow key={event.id}><TableCell className="whitespace-nowrap font-mono text-xs">{new Date(event.ts_utc).toLocaleString()}</TableCell><TableCell>{event.source}</TableCell><TableCell><Badge>{event.action}</Badge></TableCell><TableCell className="max-w-sm truncate" title={event.raw_json ?? undefined}>{eventDetail(event)}</TableCell></TableRow>) : <TableRow><TableCell colSpan={4} className="py-8 text-center text-slate-500">No local events yet.</TableCell></TableRow>}
              </TableBody>
            </Table>
          </div>
        </Card>
      </div>
    </main>
  )
}
