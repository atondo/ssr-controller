/// <reference types="mocha" />
/// <reference types="@wdio/globals/types" />

import { expect } from '@wdio/globals'

const roomIds = ['101', '102', '103'] as const

interface EventLogRow {
  time: string
  room: string
  action: string
  detail: string
  signature: string
}

interface EventLogSnapshot {
  rows: EventLogRow[]
}

let baselineEventSignature: string | null | undefined

async function readEventLogSnapshot(): Promise<EventLogSnapshot> {
  return browser.execute(() => {
    const table = Array.from(document.querySelectorAll('table')).find((candidate) => {
      const headers = Array.from(candidate.querySelectorAll('th')).map((header) => header.textContent?.trim())
      return headers.includes('Time') && headers.includes('Action')
    })
    const rows = Array.from(table?.querySelectorAll('tbody tr') ?? []).slice(0, 50).map((row) => {
      const time = row.querySelector('td:nth-child(1)')?.textContent?.trim() ?? ''
      const source = row.querySelector('td:nth-child(2)')?.textContent?.trim() ?? ''
      const room = row.querySelector('td:nth-child(3)')?.textContent?.trim() ?? ''
      const action = row.querySelector('td:nth-child(4) span')?.textContent?.trim() ?? ''
      const detail = row.querySelector('td:nth-child(5)')?.textContent?.trim() ?? ''
      return { time, room, action, detail, signature: [time, source, room, action, detail].join('|') }
    })
    return { rows }
  })
}

function roomSwitch(roomId: string) {
  return $(`button[role="switch"][aria-label*="${roomId}"]`)
}

async function waitForRoomState(roomId: string, checked: boolean) {
  const room = roomSwitch(roomId)
  await browser.waitUntil(
    async () => await room.getAttribute('data-pending') === 'false'
      && await room.getAttribute('aria-checked') === String(checked),
    { timeout: 20_000, timeoutMsg: `Room ${roomId} did not reach ${checked ? 'ON' : 'OFF'}.` },
  )
}

async function setRoomState(roomId: string, checked: boolean) {
  const room = roomSwitch(roomId)
  await room.waitForDisplayed({ timeout: 20_000 })
  if (await room.getAttribute('aria-checked') === String(checked)) return
  await room.click()
  await waitForRoomState(roomId, checked)
  await browser.pause(800)
}

async function clearSearchInput() {
  const search = await $('[aria-label="Search rooms"]')
  await search.click()
  const value = await search.getValue()
  if (value !== '') {
    await search.addValue('\uE003'.repeat(value.length))
  }
  expect(await search.getValue()).toBe('')
}

async function connectIfNeeded() {
  const room = roomSwitch('101')
  if (await room.isExisting() && await room.getAttribute('data-connected') === 'true') return

  const serialPort = await $('[aria-label="Serial port"]')
  await serialPort.waitForDisplayed({ timeout: 10_000 })
  await serialPort.click()
  const options = await $$('[role="option"]')
  let portOption: WebdriverIO.Element | undefined
  for (const candidate of options) {
    if ((await candidate.getText()).includes('/dev/ttyACM0')) {
      portOption = candidate
      break
    }
  }
  if (!portOption) throw new Error('Serial port /dev/ttyACM0 is not available.')
  await portOption.click()
  await $('button=Connect').click()
}

describe('SSR controller hardware flow', function () {
  this.timeout(120_000)

  after(async () => {
    try {
      await clearSearchInput()
    } catch {
      // Best-effort cleanup when the search input is unavailable.
    }
    try {
      await $('button=Todas').click()
    } catch {
      // Best-effort cleanup when the filter is unavailable.
    }
    for (const roomId of roomIds) {
      try {
        await setRoomState(roomId, false)
      } catch {
        // Best-effort safety cleanup after hardware assertions.
      }
    }
  })

  it('connects and waits for all rooms to be online', async () => {
    await connectIfNeeded()
    for (const roomId of roomIds) {
      const room = roomSwitch(roomId)
      await browser.waitUntil(
        async () => await room.isExisting()
          && await room.getAttribute('data-connected') === 'true'
          && await room.getAttribute('data-online') === 'true',
        { timeout: 30_000, timeoutMsg: `Room ${roomId} is not connected and online.` },
      )
    }

    const snapshot = await readEventLogSnapshot()
    baselineEventSignature = snapshot.rows[0]?.signature ?? null
  })

  it('turns rooms 101, 102, and 103 on, then off', async () => {
    for (const roomId of roomIds) await setRoomState(roomId, true)
    for (const roomId of roomIds) await setRoomState(roomId, false)
  })

  it('runs a visible 1500 ms pulse on room 103', async () => {
    const pulseInput = await $('input[aria-label*="Pulse for room"][aria-label*="103"]')
    expect(await pulseInput.isExisting()).toBe(true)
    await pulseInput.setValue('1500')
    await browser.pause(800)

    const pulseButton = await pulseInput.parentElement().$('button=Pulse')
    await pulseButton.click()
    await browser.waitUntil(
      async () => await roomSwitch('103').getAttribute('aria-checked') === 'true',
      { timeout: 20_000, timeoutMsg: 'Room 103 did not turn on for its pulse.' },
    )
    await browser.pause(800)
    await waitForRoomState('103', false)
  })

  it('searches, filters, and verifies SET/PULSE events', async () => {
    const search = await $('[aria-label="Search rooms"]')
    await search.setValue('101')
    expect(await roomSwitch('101').isDisplayed()).toBe(true)
    expect(await roomSwitch('102').isExisting()).toBe(false)
    expect(await roomSwitch('103').isExisting()).toBe(false)

    await clearSearchInput()
    await $('button=Online').click()
    for (const roomId of roomIds) expect(await roomSwitch(roomId).isDisplayed()).toBe(true)

    const eventLog = await $(
      '//section[.//button[normalize-space()="Refresh"] and .//table[.//th[normalize-space()="Time"] and .//th[normalize-space()="Action"]]]',
    )
    if (!(await eventLog.isExisting())) throw new Error('Event log container not found')
    const refresh = await eventLog.$('button=Refresh')
    await refresh.waitForDisplayed({ timeout: 20_000 })
    await refresh.click()

    if (baselineEventSignature === undefined) {
      const snapshot = await readEventLogSnapshot()
      baselineEventSignature = snapshot.rows[0]?.signature ?? null
    }

    let latestSnapshot: EventLogSnapshot = { rows: [] }
    let baselineOverflowed = false
    try {
      await browser.waitUntil(
        async () => {
          latestSnapshot = await readEventLogSnapshot()
          const baselineIndex = baselineEventSignature === null
            ? -1
            : latestSnapshot.rows.findIndex((row) => row.signature === baselineEventSignature)
          baselineOverflowed = baselineEventSignature !== null && baselineIndex === -1
          const newRows = baselineEventSignature === null || baselineOverflowed
            ? latestSnapshot.rows
            : latestSnapshot.rows.slice(0, baselineIndex)
          const actions = new Set(newRows.map((row) => row.action))
          return newRows.length > 0 && actions.has('SET') && actions.has('PULSE')
        },
        { timeout: 20_000, interval: 500 },
      )
    } catch {
      const summary = latestSnapshot.rows.slice(0, 5)
        .map((row) => `${row.time} | ${row.room} | ${row.action} | ${row.detail}`)
        .join('\n') || '<empty>'
      const overflowNote = baselineOverflowed ? ' Baseline fell outside top 50; all current rows were used.' : ''
      throw new Error(`Event log does not contain new SET and PULSE rows.${overflowNote}\n${summary}`)
    }
  })
})
