const assert = require('node:assert/strict')
const fs = require('node:fs')
const { createRequire } = require('node:module')
const root = require('node:path').resolve(__dirname, '..')
const requireFromApp = createRequire(root + '/package.json')
const ts = requireFromApp('typescript')
const vue = requireFromApp('vue')

function load(file, modules) {
  const source = fs.readFileSync(root + '/src/' + file, 'utf8')
  const js = ts.transpileModule(source, { compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 } }).outputText
  const mod = { exports: {} }
  new Function('require', 'module', 'exports', js)(name => {
    if (name in modules) return modules[name]
    throw Error(name)
  }, mod, mod.exports)
  return mod.exports
}

const { decodeRtcStatus, decodeRtcTimezone, RTC_SOURCE } = load('services/desktop.ts', {
  '@tauri-apps/api/core': {}, '@tauri-apps/api/event': {},
})
assert.equal(RTC_SOURCE.BOOT_NTP, 16)
assert.equal(RTC_SOURCE.APP_BOOT_SCREEN, 32)
function tzReply(minutes) {
  const view = new DataView(new ArrayBuffer(4))
  view.setInt32(0, minutes, true)
  return view
}
assert.equal(decodeRtcTimezone(new DataView(new ArrayBuffer(0))), null)
assert.equal(decodeRtcTimezone(tzReply(480)), 480)
assert.equal(decodeRtcTimezone(tzReply(-720)), -720)
assert.throws(() => decodeRtcTimezone(tzReply(-721)))
assert.throws(() => decodeRtcTimezone(tzReply(841)))
assert.throws(() => decodeRtcTimezone(new DataView(new ArrayBuffer(3))))
const reference = 1800000000000
function status(valid, sources = 7, interval = 3600) {
  const view = new DataView(new ArrayBuffer(56))
  ;[1, Number(valid), sources, interval].forEach((word, i) => view.setUint32(i * 4, word, true))
  view.setBigInt64(16, BigInt(valid ? reference + 1000 : 0), true)
  view.setBigInt64(24, BigInt(valid ? reference : 0), true)
  view.setBigInt64(32, -23n, true)
  view.setInt32(40, -101, true)
  view.setUint32(44, valid ? 45 : 0xffffffff, true)
  view.setUint32(48, 3, true)
  view.setUint32(52, 2, true)
  return view
}
assert.equal(decodeRtcStatus(new DataView(new ArrayBuffer(0))), null)
assert.throws(() => decodeRtcStatus(new DataView(new ArrayBuffer(55))))
assert.equal(decodeRtcStatus(status(false)).estimatedErrorMs, null)
const unknownVersion = status(true)
unknownVersion.setUint32(0, 2, true)
assert.throws(() => decodeRtcStatus(unknownVersion))
const unknownOffset = status(false)
unknownOffset.setBigInt64(32, -(1n << 63n), true)
assert.equal(decodeRtcStatus(unknownOffset).offsetMs, null)
const fixture = fs.readFileSync(root + '/../../tests/fixtures/protocol/tinyspec-rtc-v1.bin')
const sharedStatus = new DataView(fixture.buffer, fixture.byteOffset, fixture.byteLength)
assert.deepEqual(decodeRtcStatus(sharedStatus), {
  valid: true, sources: 7, interval: 3600, utcMs: reference + 1000,
  lastSyncMs: reference, offsetMs: -23, driftPpm: -101, estimatedErrorMs: 45,
  samples: 3, source: 2,
})

let now = 1000
Object.defineProperty(global, 'performance', { configurable: true, value: { now: () => now } })
const calls = []
let oldFirmware = false
let deviceStatus = status(false)
let deviceTimezone = 480
const { useInstrument } = load('composables/useInstrument.ts', {
  vue,
  '../services/desktop': {
    SAMPLING_MASK: { SPECTRUM: 1, UV: 2, ALS: 4, FLICKER: 8, PLANT: 16 },
    connectTinySpec: async () => ({ model: 'TinySpec', transport: 'BLE', serialNumber: 'TEST-RTC' }),
    disconnectTinySpec: async () => {},
    isDesktopRuntime: () => true,
    readDevicePower: async () => ({}),
    readLiveSpectrum: async () => null,
    readLiveMetric: async () => ({ state: 'unsupported' }),
    requestSamplingWindow: async () => {},
    scanTinySpec: async () => ({ devices: [], errors: [] }),
    requestManagement: async action => {
      if (!action.action.startsWith('rtc')) return new DataView(new ArrayBuffer(12))
      calls.push(action)
      if (oldFirmware) return new DataView(new ArrayBuffer(0))
      if (action.action === 'rtcTimezone') {
        if (typeof action.offsetMinutes === 'number') deviceTimezone = action.offsetMinutes
        return tzReply(deviceTimezone)
      }
      if (action.action === 'rtcSync') deviceStatus = status(true)
      if (action.action === 'rtcConfigure') deviceStatus = status(true, action.sources, action.interval)
      return deviceStatus
    },
    decodeRtcStatus,
    decodeRtcTimezone,
  },
  './useI18n': { useI18n: () => ({ copy: { value: { connection: { connected: 'Connected' } } } }) },
  './useToast': { useToast: () => ({ success() {} }) },
})
const instrument = useInstrument()
const wait = ms => new Promise(resolve => setTimeout(resolve, ms))
;(async () => {
  await instrument.connect('ble:test')
  await wait(600)
  assert.deepEqual(calls.slice(0, 3), [
    { action: 'rtcStatus', deviceId: 'ble:test' },
    { action: 'rtcTimezone', deviceId: 'ble:test' },
    { action: 'rtcSync', deviceId: 'ble:test', serial: 'TEST-RTC', automatic: true },
  ])
  assert.equal(instrument.rtc.value.valid, true)
  assert.equal(instrument.rtcTimezone.value, 480)
  await instrument.setRtcTimezone(-300)
  assert.deepEqual(calls.at(-1), { action: 'rtcTimezone', deviceId: 'ble:test', serial: 'TEST-RTC', offsetMinutes: -300 })
  assert.equal(instrument.rtcTimezone.value, -300)
  await instrument.configureRtc(10 | RTC_SOURCE.BOOT_NTP | RTC_SOURCE.APP_BOOT_SCREEN, 60)
  assert.deepEqual(calls.at(-1), { action: 'rtcConfigure', deviceId: 'ble:test', serial: 'TEST-RTC', sources: 58, interval: 60 })
  assert.equal(instrument.rtc.value.sources, 58)
  await instrument.syncRtc()
  assert.equal(calls.at(-1).automatic, false)
  now += 11000
  await wait(400)
  assert.equal(calls.at(-1).automatic, true)
  await instrument.disconnect()
  assert.equal(instrument.rtc.value, undefined)
  assert.equal(instrument.rtcTimezone.value, undefined)
  oldFirmware = true
  calls.length = 0
  await instrument.connect('ble:legacy')
  await wait(400)
  now += 11000
  await wait(400)
  assert.equal(instrument.rtc.value, null)
  assert.equal(instrument.rtcTimezone.value, null)
  assert.deepEqual(calls, [{ action: 'rtcStatus', deviceId: 'ble:legacy' }])
  await instrument.disconnect()
  console.log('RTC status, timezone decoding, automatic and manual sync, configuration, and legacy firmware passed.')
})().catch(error => { console.error(error); process.exit(1) })
