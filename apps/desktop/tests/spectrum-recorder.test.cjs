const assert = require('node:assert/strict')
const fs = require('node:fs')
const { createRequire } = require('node:module')
const root = require('node:path').resolve(__dirname, '..')
const req = createRequire(root + '/package.json')
const ts = req('typescript')
const vue = req('vue')

function load(file, modules) {
  const src = fs.readFileSync(root + '/src/' + file, 'utf8')
  const js = ts.transpileModule(src, { compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 } }).outputText
  const mod = { exports: {} }
  new Function('require', 'module', 'exports', js)(name => modules[name], mod, mod.exports)
  return mod.exports
}

function makeStatusView({ interval = 60, flush = 4, batches = 1, records = 2, capacity = 1200, retention = 72000, lastError = 0 } = {}) {
  const buf = new ArrayBuffer(13 * 4)
  const view = new DataView(buf)
  view.setUint32(0, interval, true)
  view.setUint32(4, flush, true)
  view.setUint32(8, batches, true)
  view.setUint32(12, records, true)
  view.setUint32(20, capacity, true)
  view.setUint32(28, retention, true)
  view.setInt32(32, lastError, true)
  return view
}

function makePageView({ bootId = 7, firstSlotMs = 10000, interval = 60, gainMilli = 16000, integrationUs = 50000, nextBatch = 0, nextRow = 0, done = 1, rows = [] } = {}) {
  const buf = new ArrayBuffer(72 + rows.length * 36)
  const view = new DataView(buf)
  view.setUint32(9 * 4, nextBatch, true)
  view.setUint32(10 * 4, nextRow, true)
  view.setUint32(11 * 4, done, true)
  view.setUint32(12 * 4, rows.length, true)
  view.setUint32(13 * 4, bootId, true)
  view.setUint32(14 * 4, firstSlotMs, true)
  view.setUint32(15 * 4, interval, true)
  view.setUint32(16 * 4, gainMilli, true)
  view.setUint32(17 * 4, integrationUs, true)
  rows.forEach((channels, idx) => {
    for (let ch = 0; ch < 18; ch += 1) {
      view.setUint16(72 + idx * 36 + ch * 2, channels[ch] ?? 0, true)
    }
  })
  return view
}

const calls = []
let statusReply = makeStatusView({ records: 2 })
let pageReply = makePageView({
  rows: [
    Array.from({ length: 18 }, (_, i) => 100 + i * 10),
    Array.from({ length: 18 }, (_, i) => 200 + i * 10),
  ],
})

const {
  decodeSpectrumRecorderStatus,
  decodeSpectrumRecorderPage,
  configureDeviceSpectrumRecorder,
  readDeviceSpectrumRecords,
  startDeviceSpectrumRecording,
} = load('services/spectrumRecorder.ts', {
  './desktop': {
    requestManagement: async (action) => {
      calls.push(action)
      if (action.action === 'recorderStatus') return statusReply
      if (action.action === 'configure') {
        statusReply = makeStatusView({ interval: action.interval, flush: action.flush, records: 2 })
        return statusReply
      }
      if (action.action === 'readPage') return pageReply
      if (action.action === 'start') return new DataView(new ArrayBuffer(0))
      throw new Error('Unexpected action: ' + action.action)
    },
  },
})

const storage = {}
Object.defineProperty(global, 'localStorage', { configurable: true, value: storage })
Object.defineProperties(storage, {
  setItem: { value: (key, value) => { storage[key] = value } },
  getItem: { value: key => storage[key] },
  removeItem: { value: key => { delete storage[key] } },
})

const exported = []
const { useSpectrumRecording } = load('composables/useSpectrumRecording.ts', {
  vue,
  '../services/desktop': {
    downloadTextFile: (name, body) => { exported.push({ name, body }) },
  },
})

;(async () => {
  const status = decodeSpectrumRecorderStatus(statusReply)
  assert.deepEqual(status, {
    intervalSeconds: 60,
    flushSamples: 4,
    batches: 1,
    records: 2,
    capacity: 1200,
    retentionSeconds: 72000,
    lastError: 0,
  })
  assert.throws(() => decodeSpectrumRecorderStatus(new DataView(new ArrayBuffer(48))))

  const decodedPage = decodeSpectrumRecorderPage(pageReply, false)
  assert.equal(decodedPage.rows.length, 2)
  assert.equal(decodedPage.rows[0].bootId, 7)
  assert.equal(decodedPage.rows[0].timestampMs, 10000)
  assert.equal(decodedPage.rows[1].timestampMs, 70000)

  const configured = await configureDeviceSpectrumRecorder(30, 6)
  assert.equal(configured.intervalSeconds, 30)
  assert.equal(configured.flushSamples, 6)

  statusReply = makeStatusView({ interval: 60, flush: 4, records: 2 })
  let observedStatus = null
  const result = await readDeviceSpectrumRecords(() => true, (s) => { observedStatus = s })
  assert.equal(observedStatus.records, 2)
  assert.equal(result.records.length, 2)
  assert.equal(result.records[0].elapsedMs, 0)
  assert.equal(result.records[1].elapsedMs, 60000)
  assert.equal(result.sessions.get(7).length, 2)

  await startDeviceSpectrumRecording()
  assert(calls.some(c => c.action === 'start'))

  // Test device session import, deduplication, calibration/summary persistence and export
  const store = useSpectrumRecording()
  const calFactors = Array.from({ length: 13 }, () => 65536)
  const summaries = new Map([[7, [
    { peakNm: 555, directRa: 92.5, lux: 310.2, cctK: 4800, duv: 0.001 },
    { peakNm: 556, directRa: 93.1, lux: 325.4, cctK: 4820, duv: 0.001 },
  ]]])
  store.importDeviceSessions('SN-001', result.sessions, calFactors, summaries)
  store.importDeviceSessions('SN-001', result.sessions, calFactors, summaries)
  assert.equal(store.sessions.value.length, 1)
  assert.equal(store.selected.value.source, 'device')
  assert.equal(store.selected.value.deviceSessionId, 7)
  assert.equal(store.selected.value.calibrationFactors.length, 13)
  assert.equal(store.selected.value.samples.length, 2)
  assert.equal(store.selected.value.samples[1].at, 60000)
  assert.equal(store.selected.value.samples[1].lux, 325.4)
  assert.equal(store.selected.value.samples[1].cctK, 4820)
  assert.equal(store.selected.value.samples[1].peakNm, 556)

  assert(store.exportSelected('csv'))
  assert(exported.at(-1).body.includes('elapsed_ms,device_timestamp_ms,source'))
  assert(exported.at(-1).body.includes('60000,70000,device'))
  assert(store.exportSelected('json'))
  assert(exported.at(-1).body.includes('tinyspec.spectrum-recording.v1'))

  // Test live continuous monitoring
  store.intervalMs.value = 5000
  store.start('ble:test', 1000)
  store.accept(
    {
      frame: {
        timestampMs: 2000,
        integrationUs: 25000,
        gainMilli: 8000,
        flags: 0,
        wavelengthNm: [405, 425, 450, 475, 515, 555, 600, 640, 690, 745, 855, 900],
        counts: [10, 20, 30, 40, 50, 60, 70, 80, 90, 100, 110, 120],
      },
      lux: 450.5,
      cctK: 5200,
      ra: 94.2,
      peakNm: 555,
    },
    'ble:test',
  )
  assert.equal(store.selected.value.samples.length, 1)
  assert.equal(store.selected.value.samples[0].lux, 450.5)
  assert.equal(store.selected.value.samples[0].cctK, 5200)
  assert.equal(store.selected.value.wavelengthNm.length, 12)
  store.stop()

  // Verify persistence across store instances
  const reloaded = useSpectrumRecording()
  assert.equal(reloaded.sessions.value.length, 2)

  // Verify deletion
  assert(reloaded.deleteSelected())
  assert.equal(reloaded.sessions.value.length, 1)

  console.log('Spectrum recorder wire format, status, import, live monitoring, persistence and export passed')
})().catch(e => { console.error(e); process.exitCode = 1 })
