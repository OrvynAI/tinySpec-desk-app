const assert = require('node:assert/strict')
const fs = require('node:fs')
const { createRequire } = require('node:module')
const root = require('node:path').resolve(__dirname, '..')
const requireFromApp = createRequire(root + '/package.json')
const ts = requireFromApp('typescript')
const vue = requireFromApp('vue')
const calls = []
let instrument
let delayedSpectrum
const sleep = ms => new Promise(resolve => setTimeout(resolve, ms))
const record = (kind, value) => calls.push([instrument?.activeView.value, kind, value])
const mock = {
  SAMPLING_MASK: {SPECTRUM:1,UV:2,ALS:4,FLICKER:8,PLANT:16},
  connectTinySpec: async () => ({ model:'tinySpec',transport:'BLE' }),
  disconnectTinySpec: async () => {},
  isDesktopRuntime: () => false,
  readDevicePower: async () => ({}),
  requestManagement: async () => new DataView(new ArrayBuffer(4)),
  requestSamplingWindow: async (mask, duration) => {record('window', [mask,duration]); await sleep(15)},
  readLiveSpectrum: async () => {record('spectrum'); if(delayedSpectrum) await delayedSpectrum; return null},
  readLiveMetric: async kind => {record('metric',kind); return {state:'unsupported'}},
  readFlickerWaveform: async () => {record('waveform'); return null},
  scanTinySpec: async () => ({devices:[],errors:[]}),
  setDevicePage: async page => {record('devicePage',page)},
}
const source=fs.readFileSync(root+'/src/composables/useInstrument.ts','utf8')
const js=ts.transpileModule(source,{compilerOptions:{module:ts.ModuleKind.CommonJS,target:ts.ScriptTarget.ES2022}}).outputText
const mod={exports:{}}
new Function('require','module','exports',js)(name => {
  if(name==='vue') return vue
  if(name==='../services/desktop') return mock
  if(name==='./useI18n') return {useI18n:()=>({copy:{value:{connection:{connected:'Connected'},flicker:{noWaveform:'Unavailable'}}}})}
  if(name==='./useToast') return {useToast:()=>({success(){}})}
  throw Error(name)
},mod,mod.exports)
instrument=mod.exports.useInstrument()
;(async()=>{
  let resolveSpectrum
  delayedSpectrum=new Promise(resolve=>{resolveSpectrum=resolve})
  await instrument.connect('test')
  await sleep(40)
  assert(calls.some(c=>c[1]==='spectrum'))
  instrument.activeView.value='flicker'
  resolveSpectrum(); delayedSpectrum=null
  await sleep(1550)
  await instrument.ensureBackgroundSampling('quality') // inactive KeepAlive component
  let page=calls.filter(c=>c[0]==='flicker')
  assert(page.filter(c=>c[1]==='waveform').length>=2, 'Flicker waveform should refresh automatically')
  assert(page.some(c=>c[1]==='window'&&c[2][0]===8)); assert(page.some(c=>c[1]==='metric'&&c[2]==='flicker'))
  assert(page.every(c=>c[1]==='waveform'||(c[1]==='window'&&c[2][0]===8)||(c[1]==='metric'&&c[2]==='flicker')), JSON.stringify(page))
  for (const [name,mask,metric] of [['uv',2,'ultraviolet'],['cie',1,'color'],['quality',1,'color'],['plant',16,null],['glass',3,null],['blueLight',1,null],['ir',0,null],['flash',0,null],['settings',0,null],['updates',0,null],['diagnostics',1,'color']]) {
    instrument.activeView.value=name; await sleep(350)
    page=calls.filter(c=>c[0]===name)
    if(mask) assert(page.some(c=>c[1]==='window'&&c[2][0]===mask), name+JSON.stringify(page))
    if(metric) assert(page.some(c=>c[1]==='metric'&&c[2]===metric),name+JSON.stringify(page))
    assert(page.every(c=>(c[1]==='window'&&c[2][0]===mask)||(c[1]==='metric'&&c[2]===metric)),name+JSON.stringify(page))
  }
  instrument.activeView.value='ir'; instrument.autoSyncPage.value=true
  await sleep(30)
  assert(!calls.some(c=>c[0]==='ir'&&c[1]==='devicePage'), 'IR auto-sync waits for protocol detection')
  instrument.irHighSpeedSupported.value=true; await sleep(30)
  assert(calls.some(c=>c[0]==='ir'&&c[1]==='devicePage'&&c[2]===12), 'High-speed IR syncs the device IR page')
  instrument.irHighSpeedSupported.value=false; await sleep(30)
  assert(calls.some(c=>c[0]==='ir'&&c[1]==='devicePage'&&c[2]===0), 'Legacy IR syncs the spectrum page')
  instrument.autoSyncPage.value=false
  instrument.activeView.value='spectrum'; await sleep(350)
  assert(calls.filter(c=>c[0]==='spectrum'&&c[1]==='spectrum').length>=2)
  await instrument.disconnect()
  console.log('Page sampling passed: 13 views, no old spectral continuation, hidden-page renewal rejected, return to spectrum works.')
})().catch(error=>{console.error(error);process.exit(1)})
