const assert = require('node:assert/strict')
const fs = require('node:fs')
const path = require('node:path')
const { createRequire } = require('node:module')
const fromApp = createRequire(path.resolve(__dirname, '../package.json'))
const ts = fromApp('typescript')
const vue = fromApp('vue')
const hooks = {}
const events = new Map()
let timer
let reads = 0
let diagnostics = 0
let sleepState = { enabled: false, intervalS: 60 }
const sleepWrites = []
const connected = vue.ref(true)
let status = {
  mqtt: { broker: 'broker.test', tls: true, caSaved: true, enabled: true, connected: true, mode: 'full' },
  wifi: { available: true, mode: 1, hasIp: true },
  ble: { ready: false },
}
const modules = {
  '@lucide/vue': {},
  vue: { ...vue, ...Object.fromEntries(['onMounted', 'onActivated', 'onDeactivated', 'onUnmounted'].map(name => [name, fn => { hooks[name] = fn }])) },
  '../composables/useI18n': { useI18n: () => ({ copy: { value: { ha: {} } } }) },
  '../composables/useInstrument': { useInstrument: () => ({ connected }) },
  '../composables/useToast': { useToast: () => ({ push() {} }) },
  '../services/desktop': {
    readConnectionStatus: async () => { reads++; return structuredClone(status) },
    readMqttDiagnostics: async () => { diagnostics++; return { tlsError: 0, tlsStack: 0, certificateVerifyFlags: 0 } },
    readMqttSleepStatus: async () => (sleepState ? structuredClone(sleepState) : null),
    configureMqttSleep: async (enabled, intervalS) => {
      sleepWrites.push({ enabled, intervalS })
      sleepState = { enabled, intervalS }
      return structuredClone(sleepState)
    },
  },
}
const source = fs.readFileSync(path.resolve(__dirname, '../src/components/HaSettings.vue'), 'utf8').split('<script setup lang="ts">')[1].split('</script>')[0]
const js = ts.transpileModule(source + '\nmodule.exports = { haState, mqttActive, mqttSleep, sleepInterval, toggleSleepReporting, saveSleepInterval, refresh }', { compilerOptions: { module: ts.ModuleKind.CommonJS } }).outputText
const mod = { exports: {} }
const add = (name, fn) => events.set(name, fn)
const remove = name => events.delete(name)
new Function('require', 'module', 'exports', 'defineProps', 'window', 'document', 'setInterval', 'clearInterval', js)(
  name => modules[name], mod, mod.exports, () => ({ supported: (1 << 9) | (1 << 10) }),
  { addEventListener: add, removeEventListener: remove },
  { visibilityState: 'visible', addEventListener: add, removeEventListener: remove },
  fn => { timer = fn; return 1 }, () => { timer = undefined },
)
const state = mod.exports
const settle = async () => { for (let i = 0; i < 12; i++) await Promise.resolve() }
;(async () => {
  hooks.onMounted(); hooks.onActivated(); await settle()
  assert.equal(reads, 1, 'mount + activation must not duplicate queries')
  assert.equal(state.haState.value, 'publishing')
  assert.deepEqual(state.mqttSleep.value, { enabled: false, intervalS: 60 })
  state.toggleSleepReporting(); await settle()
  assert.deepEqual(sleepWrites.at(-1), { enabled: true, intervalS: 60 })
  assert.equal(state.mqttSleep.value.enabled, true)
  state.sleepInterval.value = 300
  state.saveSleepInterval(); await settle()
  assert.deepEqual(sleepWrites.at(-1), { enabled: true, intervalS: 300 })
  assert.equal(state.mqttSleep.value.intervalS, 300)
  state.toggleSleepReporting(); await settle()
  assert.deepEqual(sleepWrites.at(-1), { enabled: false, intervalS: 300 })
  assert.equal(state.mqttSleep.value.enabled, false)
  sleepState = null
  await state.refresh()
  assert.equal(state.mqttSleep.value, null, 'legacy firmware without sleep command must degrade to null')
  status.mqtt.connected = false
  status.wifi.mode = 3
  await state.refresh()
  assert.equal(state.haState.value, 'setup', 'portal suspension must not be a Broker failure')
  status.wifi = { available: false, mode: 0, hasIp: false }
  status.ble.ready = true
  await state.refresh()
  assert.equal(state.haState.value, 'setup', 'Bluetooth suspension must not be a Broker failure')
  status.ble.ready = false
  await state.refresh()
  assert.equal(state.haState.value, 'failed', 'a real disconnected measurement state remains a failure')
  assert.ok(diagnostics > 0)
  hooks.onDeactivated()
  assert.equal(timer, undefined)
  assert.equal(events.size, 0)
  status.mqtt.connected = true
  status.mqtt.mode = 'compact'
  hooks.onActivated(); await settle()
  assert.equal(state.mqttActive.value.mode, 'compact', 'returning to cached Settings must read external changes')
  status.mqtt.mode = 'full'
  timer(); await settle()
  assert.equal(state.mqttActive.value.mode, 'full', 'visible status must follow changes made in HA')
  status.mqtt.mode = 'compact'
  events.get('focus')(); await settle()
  assert.equal(state.mqttActive.value.mode, 'compact', 'returning from HA must refresh immediately')
  const count = reads
  connected.value = false
  await settle(); timer(); await settle()
  assert.equal(reads, count, 'disconnected UI must not poll the old session')
  hooks.onUnmounted()
  console.log('HA status passed: portal/Bluetooth suspension, genuine failure, cached-view activation, live refresh, focus, disconnect and cleanup.')
})().catch(error => { console.error(error); process.exit(1) })
