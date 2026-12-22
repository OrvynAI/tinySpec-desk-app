const assert = require('node:assert/strict')
const fs = require('node:fs')
const { createRequire } = require('node:module')

const root = require('node:path').resolve(__dirname, '..')
const requireFromApp = createRequire(root + '/package.json')
const ts = requireFromApp('typescript')
const vue = requireFromApp('vue')

const sleep = ms => new Promise(resolve => setTimeout(resolve, ms))

function createHarness() {
  const warnings = []
  const errors = []
  let disconnectCalls = 0
  let scanCalls = 0
  let connectionLostHandler = null
  let managementError = null
  let metricError = null

  const mock = {
    SAMPLING_MASK: { SPECTRUM: 1, UV: 2, ALS: 4, FLICKER: 8, PLANT: 16 },
    DEVICE_PAGE_RELEASE: 0xfd,
    DEVICE_PAGE_STANDBY: 0xfe,
    connectTinySpec: async () => ({ model: 'TinySpec', transport: 'USB', serialNumber: 'AABBCCDDEEFF', firmwareVersion: '1.54', protocolVersion: 1 }),
    disconnectTinySpec: async () => { disconnectCalls += 1 },
    isDesktopRuntime: () => true,
    onInstrumentConnectionLost: async handler => {
      connectionLostHandler = handler
      return () => { connectionLostHandler = null }
    },
    readDevicePower: async () => ({ mv: 4100, percent: 90, usb: true, charging: false }),
    decodeRtcStatus: () => null,
    decodeRtcTimezone: () => null,
    requestManagement: async () => {
      if (managementError) throw managementError
      return new DataView(new ArrayBuffer(12))
    },
    requestSamplingWindow: async () => {},
    readLiveSpectrum: async () => null,
    readLiveMetric: async () => {
      if (metricError) throw metricError
      return { state: 'unsupported' }
    },
    readFlickerWaveform: async () => null,
    scanTinySpec: async () => {
      scanCalls += 1
      return { devices: [], errors: [] }
    },
    setDevicePage: async () => [],
  }

  const source = fs.readFileSync(root + '/src/composables/useInstrument.ts', 'utf8')
  const js = ts.transpileModule(source, {
    compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 },
  }).outputText
  const mod = { exports: {} }
  new Function('require', 'module', 'exports', js)(name => {
    if (name === 'vue') return vue
    if (name === '../services/desktop') return mock
    if (name === './useI18n') {
      return {
        useI18n: () => ({
          copy: {
            value: {
              connection: {
                connected: 'Connected',
                lost: 'Connection lost',
                lostToast: 'Connection to the instrument was lost',
                remoteRevokedToast: 'Remote control disconnected by instrument',
                pageLinkUncertain: 'Link uncertain',
              },
              flicker: { noWaveform: 'Unavailable' },
            },
          },
        }),
      }
    }
    if (name === './useToast') {
      return {
        useToast: () => ({
          success() {},
          warning(msg) { warnings.push(msg) },
          error(msg) { errors.push(msg) },
        }),
      }
    }
    throw Error(name)
  }, mod, mod.exports)

  const instrument = mod.exports.useInstrument()
  return {
    instrument,
    warnings,
    errors,
    getDisconnectCalls: () => disconnectCalls,
    getScanCalls: () => scanCalls,
    emitConnectionLost: event => connectionLostHandler && connectionLostHandler(event),
    setManagementError: err => { managementError = err },
    setMetricError: err => { metricError = err },
  }
}

;(async () => {
  // 1. Backend event transitions connected -> lost on any page (e.g. settings).
  {
    const h = createHarness()
    h.instrument.startLifecycle()
    await sleep(20)
    h.instrument.activeView.value = 'settings'
    await h.instrument.connect('usb:/dev/cu.usbmodem1')
    assert.equal(h.instrument.phase.value, 'connected')
    const scansBefore = h.getScanCalls()
    h.emitConnectionLost({ reason: 'lost', message: 'Broken pipe' })
    assert.equal(h.instrument.phase.value, 'lost')
    assert.equal(h.instrument.connected.value, false)
    assert.equal(h.warnings.length, 1)
    assert.equal(h.getScanCalls(), scansBefore + 1)
    // Duplicate event is a no-op.
    h.emitConnectionLost({ reason: 'lost', message: 'Broken pipe' })
    assert.equal(h.warnings.length, 1)
    h.instrument.stopLifecycle()
  }

  // 2. Heartbeat on settings view detects Broken pipe and drops connection,
  //    while protocol rejection (status 5) keeps the connection alive.
  {
    const h = createHarness()
    h.instrument.activeView.value = 'settings'
    h.setManagementError('Runtime query rejected (5)')
    await h.instrument.connect('usb:/dev/cu.usbmodem1')
    await sleep(60)
    assert.equal(h.instrument.phase.value, 'connected', 'status 5 must not drop connection')

    h.setManagementError('Broken pipe')
    // Re-connect on settings so heartbeat runs immediately on next connect.
    await h.instrument.disconnect()
    await h.instrument.connect('usb:/dev/cu.usbmodem1')
    await sleep(60)
    assert.equal(h.instrument.phase.value, 'lost', 'Broken pipe in heartbeat must drop connection')
    assert.equal(h.instrument.connected.value, false)
    h.instrument.stopLifecycle()
  }

  // 3. Metric polling on non-spectrum views (e.g. uv) detects Broken pipe.
  {
    const h = createHarness()
    h.instrument.activeView.value = 'uv'
    h.setMetricError('Broken pipe')
    await h.instrument.connect('usb:/dev/cu.usbmodem1')
    await sleep(60)
    assert.equal(h.instrument.phase.value, 'lost', 'Broken pipe in metric poll must drop connection')
    assert.equal(h.instrument.connected.value, false)
    h.instrument.stopLifecycle()
  }

  // 4. Backend 'released' event (firmware upgrade) transitions to idle without warning toast.
  {
    const h = createHarness()
    h.instrument.startLifecycle()
    await sleep(20)
    h.instrument.activeView.value = 'updates'
    await h.instrument.connect('usb:/dev/cu.usbmodem1')
    assert.equal(h.instrument.phase.value, 'connected')
    h.emitConnectionLost({ reason: 'released', message: 'Released session for firmware update' })
    assert.equal(h.instrument.phase.value, 'idle')
    assert.equal(h.warnings.length, 0)
    h.instrument.stopLifecycle()
  }

  console.log('Disconnect detection passed: backend events, heartbeat Broken pipe, metric poll Broken pipe, protocol status 5 preserved, upgrade release.')
})().catch(error => {
  console.error(error)
  process.exit(1)
})
