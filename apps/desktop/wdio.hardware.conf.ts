import net from 'node:net'
import path from 'node:path'
import { spawn, type ChildProcess } from 'node:child_process'
import { closeSync, openSync } from 'node:fs'
import { fileURLToPath } from 'node:url'

const configDirectory = fileURLToPath(new URL('.', import.meta.url))
let driverProcess: ChildProcess | undefined

async function canConnect(port: number) {
  return new Promise<boolean>((resolve) => {
    const socket = net.createConnection({ host: '127.0.0.1', port })
    socket.setTimeout(250)
    socket.once('connect', () => {
      socket.destroy()
      resolve(true)
    })
    socket.once('timeout', () => {
      socket.destroy()
      resolve(false)
    })
    socket.once('error', () => resolve(false))
  })
}

async function waitForDriver(timeoutMs = 10_000) {
  const deadline = Date.now() + timeoutMs
  while (Date.now() < deadline) {
    if (driverProcess?.exitCode != null) {
      throw new Error(`tauri-driver exited before listening (code ${driverProcess.exitCode}).`)
    }
    if (await canConnect(4444)) return
    await new Promise((resolve) => setTimeout(resolve, 100))
  }
  throw new Error('Timed out waiting for tauri-driver to listen on 127.0.0.1:4444.')
}

function stopDriver() {
  if (!driverProcess || driverProcess.exitCode != null) return
  driverProcess.kill('SIGTERM')
}

process.once('SIGINT', stopDriver)
process.once('SIGTERM', stopDriver)

export const config = {
  port: 4444,
  hostname: '127.0.0.1',
  specs: ['./e2e-hw/**/*.spec.ts'],
  maxInstances: 1,
  capabilities: [{
    'tauri:options': {
      application: path.resolve(configDirectory, 'src-tauri/target/debug/ssr-controller'),
    },
  }],
  framework: 'mocha',
  reporters: ['spec'],
  mochaOpts: { ui: 'bdd', timeout: 60_000 },
  async onPrepare() {
    const logFd = openSync('/tmp/ssr-controller-tauri-driver.log', 'a')
    try {
      driverProcess = spawn('tauri-driver', ['--port', '4444'], { stdio: ['ignore', logFd, logFd] })
    } finally {
      closeSync(logFd)
    }
    driverProcess.once('error', (error) => {
      if ((error as NodeJS.ErrnoException).code === 'ENOENT') {
        driverProcess = undefined
      }
    })
    try {
      await waitForDriver()
    } catch (error) {
      stopDriver()
      throw error
    }
  },
  onComplete() {
    stopDriver()
  },
}
