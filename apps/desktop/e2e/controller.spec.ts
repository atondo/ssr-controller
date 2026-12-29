import { expect, test } from '@playwright/test'

const connectedStatus = {
  ok: true,
  ssr: 0,
  pulse_active: false,
  watchdog_ms: 0,
  uptime_ms: 1000,
  fault: '',
}

test('controls the controller through mocked Tauri IPC', async ({ page }) => {
  await page.addInitScript(({ initialStatus }) => {
    const callbacks = new Map<number, (value: unknown) => unknown>()
    const listeners = new Map<string, number>()
    let callbackId = 0
    let eventId = 0
    let connected = false
    let ssr = 0
    let pulseActive = false

    const emit = (event: string, payload: unknown) => {
      const id = listeners.get(event)
      if (id != null) callbacks.get(id)?.({ event, id: ++eventId, payload })
    }

    const status = () => ({ ...initialStatus, ssr, pulse_active: pulseActive })

    window.__TAURI_INTERNALS__ = {
      transformCallback(callback: (value: unknown) => unknown) {
        const id = ++callbackId
        callbacks.set(id, callback)
        return id
      },
      unregisterCallback(id: number) {
        callbacks.delete(id)
      },
      async invoke(command: string, args?: Record<string, unknown>) {
        if (command === 'plugin:event|listen') {
          const event = args!.event as string
          const id = args!.handler as number
          listeners.set(event, id)
          return ++eventId
        }
        if (command === 'plugin:event|unlisten') return null
        if (command === 'list_ports') return [{ name: '/dev/ttyACM0', serial_number: 'c3', vendor_id: 0x303a, product_id: 0x1001 }]
        if (command === 'list_events') return []
        if (command === 'list_settings') return []
        if (command === 'connect_port') {
          connected = true
          queueMicrotask(() => {
            emit('connection-state', { phase: 'connected', port: '/dev/ttyACM0', error: null })
            emit('controller-status', status())
          })
          return { phase: 'connected', port: '/dev/ttyACM0', error: null }
        }
        if (command === 'disconnect_port') {
          connected = false
          ssr = 0
          pulseActive = false
          queueMicrotask(() => emit('connection-state', { phase: 'manually_disconnected', port: null, error: null }))
          return { phase: 'manually_disconnected', port: null, error: null }
        }
        if (command === 'set_state') {
          if (!connected) throw new Error('not connected')
          ssr = args!.state ? 1 : 0
          queueMicrotask(() => emit('controller-status', status()))
          return null
        }
        if (command === 'start_pulse') {
          ssr = 1
          pulseActive = true
          queueMicrotask(() => emit('controller-status', status()))
          setTimeout(() => {
            ssr = 0
            pulseActive = false
            emit('controller-status', status())
          }, args!.ms as number)
          return null
        }
        if (command === 'set_watchdog') return null
        throw new Error(`unexpected invoke: ${command}`)
      },
    }
  }, { initialStatus: connectedStatus })

  await page.goto('/')
  await expect(page.getByText('manually disconnected')).toBeVisible()

  await page.getByRole('button', { name: 'Connect', exact: true }).click()
  await expect(page.getByText('connected · /dev/ttyACM0')).toBeVisible()
  await expect(page.getByText('OFF', { exact: true })).toBeVisible()

  const power = page.getByRole('switch', { name: 'Toggle SSR output' })
  await power.click()
  await expect(page.getByText('ON', { exact: true })).toBeVisible()
  await power.click()
  await expect(page.getByText('OFF', { exact: true })).toBeVisible()

  await page.getByLabel('Timed pulse').fill('300')
  await page.getByRole('button', { name: 'Start pulse' }).click()
  await expect(page.getByRole('dialog')).toBeVisible()
  await page.getByRole('button', { name: 'Confirm pulse' }).click()
  await expect(page.getByText('Active', { exact: true })).toBeVisible()
  await expect(page.getByText('Idle', { exact: true })).toBeVisible()
  await expect(page.getByText('OFF', { exact: true })).toBeVisible()

  await page.getByRole('button', { name: 'Disconnect' }).click()
  await expect(page.getByText('manually disconnected')).toBeVisible()
  await expect(power).toBeDisabled()
})
