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
const bytes = fs.readFileSync(root + '/../../tests/fixtures/protocol/tinyspec-plant-recorder-v1.bin')
const fixture = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength)
const emptyBuf = new ArrayBuffer(364)
const emptyView = new DataView(emptyBuf)
emptyView.setUint32(0, 60, true)
emptyView.setUint32(4, 1, true)
emptyView.setUint32(20, 100, true)
emptyView.setUint32(32, 6000, true)
emptyView.setUint32(44, 1, true)
const calls = []
let reply = fixture
const { decodePlantRecorderPage, readDevicePlantSessions, readDevicePlantStatus } = load('services/plantRecorder.ts', {
  './desktop': { requestManagement: async action => { calls.push(action); return reply } },
})
const page = decodePlantRecorderPage(fixture)
assert.equal(page.samples[0].ppfd, 500)
assert.equal(page.samples[0].dose, 4294.967303)
assert.equal(page.samples[0].elapsedMs, 120000)
assert.equal(page.capacity, 100)
assert.equal(page.retentionSeconds, 6000)
assert.throws(() => decodePlantRecorderPage(new DataView(new ArrayBuffer(363))))
const badCadence = new DataView(Uint8Array.from(bytes).buffer)
badCadence.setUint32(0, 30, true)
assert.throws(() => decodePlantRecorderPage(badCadence))
const emptyDecoded = decodePlantRecorderPage(emptyView)
assert.equal(emptyDecoded.samples.length, 0)
assert.equal(emptyDecoded.done, true)
const storage = {}
Object.defineProperty(global, 'localStorage', { configurable: true, value: storage })
Object.defineProperties(storage, {
  setItem: { value: (key, value) => { storage[key] = value } },
  getItem: { value: key => storage[key] },
  removeItem: { value: key => { delete storage[key] } },
})
let csv
const { usePlantRecording } = load('composables/usePlantRecording.ts', {
  vue, '../services/desktop': { downloadTextFile: (_, body) => { csv = body } },
})
;(async () => {
  const status = await readDevicePlantStatus('ble:test', 'TEST')
  assert.deepEqual(status, { records: 1, capacity: 100, retentionSeconds: 6000, batches: 1, lastError: 0 })
  let observedStatus = null
  const sessions = await readDevicePlantSessions('ble:test', 'TEST', () => true, s => { observedStatus = s })
  assert.equal(calls[0].serial, 'TEST')
  assert.equal(calls[0].action, 'plantReadPage')
  assert.deepEqual(observedStatus, status)
  const store = usePlantRecording()
  store.importDeviceSessions('TEST', sessions)
  store.importDeviceSessions('TEST', sessions)
  assert.equal(store.sessions.value.length, 1)
  assert.equal(store.selected.value.samples[0].dose, 4294.967303)
  assert.equal(store.selected.value.samples[0].at, 120000)
  assert.equal(store.selected.value.source, 'device')
  assert(store.exportSelected())
  assert(csv.includes('elapsed_ms,source') && csv.includes('120000,device'))
  assert.equal(usePlantRecording().sessions.value.length, 1)
  reply = emptyView
  const emptySessions = await readDevicePlantSessions('ble:test', 'TEST', () => true)
  assert.equal(emptySessions.size, 0)
  assert.equal(await readDevicePlantSessions('ble:test', 'TEST', () => false), null)
  console.log('Plant recorder wire format, status, empty Flash, import, persistence and CSV passed')
})().catch(e => { console.error(e); process.exitCode = 1 })
