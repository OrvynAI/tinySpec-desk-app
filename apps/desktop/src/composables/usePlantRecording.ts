import { computed, ref } from 'vue'
import { downloadTextFile, type PlantCacheData } from '../services/desktop'
import type { DevicePlantSample } from '../services/plantRecorder'

const storagePrefix = 'tinyspec.plant-recording.v1.'
const sampleLimit = 10000

export interface PlantSample {
  at: number
  timestampMs: number
  ppfd: number
  modelId?: number | null
  calibrationId?: number | null
  gapBefore?: boolean
  dose: number
}

export interface PlantSession {
  id: string
  startedAt: number
  intervalMs: number
  deviceId: string
  source?: 'device'
  deviceSessionId?: number
  samples: PlantSample[]
}

export function usePlantRecording() {
  const sessions = ref<PlantSession[]>([])
  const selectedId = ref('')
  const intervalMs = ref(60000)
  const activeId = ref('')
  const storageError = ref(false)
  const limitReached = ref(false)
  const selected = computed(() => sessions.value.find(session => session.id === selectedId.value))
  const recording = computed(() => Boolean(activeId.value))
  let continuous = false
  let lastFrame: number | undefined
  let lastSampleAt = 0

  try {
    for (const key of Object.keys(localStorage)) {
      if (!key.startsWith(storagePrefix)) continue
      try {
        const session = JSON.parse(localStorage.getItem(key) ?? 'null') as PlantSession | null
        if (session?.id && typeof session.startedAt === 'number' && Array.isArray(session.samples)) {
          sessions.value.push(session)
        }
      } catch {
        storageError.value = true
      }
    }
    sessions.value.sort((a, b) => (b.startedAt - a.startedAt) || ((b.deviceSessionId ?? 0) - (a.deviceSessionId ?? 0)))
    selectedId.value = sessions.value[0]?.id ?? ''
  } catch {
    storageError.value = true
  }

  function stop() {
    const stoppingId = activeId.value
    activeId.value = ''
    continuous = false
    if (!stoppingId) return
    const target = sessions.value.find(session => session.id === stoppingId)
    if (target && target.samples.length === 0) {
      sessions.value = sessions.value.filter(session => session.id !== stoppingId)
      if (selectedId.value === stoppingId) {
        selectedId.value = sessions.value[0]?.id ?? ''
      }
    }
  }

  function start(deviceId: string, currentTimestamp?: number) {
    const startedAt = Date.now()
    const id = `${startedAt}-${globalThis.crypto.randomUUID()}`
    sessions.value.unshift({ id, startedAt, intervalMs: intervalMs.value, deviceId, samples: [] })
    activeId.value = selectedId.value = id
    storageError.value = limitReached.value = continuous = false
    lastSampleAt = 0
    lastFrame = currentTimestamp
  }

  function gap() {
    continuous = false
  }

  function accept(frame: PlantCacheData, deviceId: string) {
    const session = sessions.value.find(item => item.id === activeId.value)
    if (!session) return
    if (session.deviceId !== deviceId) {
      stop()
      return
    }
    if (frame.ppfd == null || !Number.isFinite(frame.ppfd) || frame.ppfd < 0) {
      gap()
      return
    }
    if (frame.timestampMs === lastFrame) return
    lastFrame = frame.timestampMs
    const previous = session.samples.at(-1)
    const at = Date.now()
    const monotonicNow = performance.now()
    const elapsed = previous ? monotonicNow - lastSampleAt : 0
    const deviceDelta = previous ? (frame.timestampMs - previous.timestampMs) >>> 0 : 0
    if (previous && continuous && elapsed < session.intervalMs) return
    const adjacent = previous && continuous && elapsed > 0 &&
      elapsed <= session.intervalMs * 2 && previous.modelId === frame.modelId &&
      previous.calibrationId === frame.calibrationId && deviceDelta > 0 && deviceDelta <= session.intervalMs * 2

    const increment = previous && adjacent ? (previous.ppfd + frame.ppfd) * deviceDelta / 2e9 : 0
    session.samples.push({
      at,
      timestampMs: frame.timestampMs,
      ppfd: frame.ppfd,
      modelId: frame.modelId,
      calibrationId: frame.calibrationId,
      gapBefore: !adjacent,
      dose: (previous?.dose ?? 0) + increment,
    })
    try {
      localStorage.setItem(storagePrefix + session.id, JSON.stringify(session))
      lastSampleAt = monotonicNow
      continuous = true
    } catch {
      session.samples.pop()
      storageError.value = true
      stop()
    }
    if (session.samples.length >= sampleLimit) {
      limitReached.value = true
      stop()
    }
  }

  function importDeviceSessions(deviceId: string, records: Map<number, DevicePlantSample[]>) {
    let newestId = ''
    let lastStamp = 0
    for (const [deviceSessionId, rows] of records) {
      if (!rows.length) continue
      // Repeated downloads of a retained session merge overlapping rows. A
      // reused session number after firmware installation must not overwrite
      // an earlier local recording, so require matching data at an overlap.
      const incoming = new Map(rows.map(row => [row.elapsedMs, row]))
      const existing = sessions.value.find(session => {
        if (session.source !== 'device' || session.deviceId !== deviceId || session.deviceSessionId !== deviceSessionId) return false
        let overlap = false
        for (const sample of session.samples) {
          const row = incoming.get(sample.at)
          if (!row) continue
          if (sample.timestampMs !== row.timestampMs || sample.ppfd !== row.ppfd || sample.dose !== row.dose ||
            sample.modelId !== row.modelId || sample.calibrationId !== row.calibrationId) return false
          overlap = true
        }
        return overlap
      })
      const byElapsed = new Map((existing?.samples ?? []).map(sample => [sample.at, sample]))
      for (const row of rows) {
        byElapsed.set(row.elapsedMs, {
          at: row.elapsedMs, timestampMs: row.timestampMs, ppfd: row.ppfd, dose: row.dose,
          modelId: row.modelId, calibrationId: row.calibrationId,
        })
      }
      const samples = [...byElapsed.values()].sort((a, b) => a.at - b.at)
      samples.forEach((sample, index) => {
        const previous = samples[index - 1]
        sample.gapBefore = !previous || ((sample.timestampMs - previous.timestampMs) >>> 0) !== 60000 ||
          sample.modelId !== previous.modelId || sample.calibrationId !== previous.calibrationId
      })
      const startedAt = existing?.startedAt ?? Math.max(Date.now(), lastStamp + 1)
      lastStamp = Math.max(lastStamp, startedAt)
      const session: PlantSession = {
        id: existing?.id ?? `${startedAt}-${globalThis.crypto.randomUUID()}`,
        startedAt, intervalMs: 60000,
        deviceId, source: 'device', deviceSessionId, samples,
      }
      try {
        localStorage.setItem(storagePrefix + session.id, JSON.stringify(session))
      } catch {
        storageError.value = true
        // The retrieved rows remain available for viewing and CSV export.
      }
      sessions.value = [session, ...sessions.value.filter(item => item.id !== session.id)]
      newestId = session.id
    }
    if (newestId) selectedId.value = newestId
  }

  function exportSelected(): boolean {
    if (!selected.value?.samples.length) return false
    const rows = selected.value.samples.map(sample =>
      [selected.value?.source === 'device' ? '' : new Date(sample.at).toISOString(),
        sample.timestampMs, sample.ppfd, sample.dose, sample.modelId, sample.calibrationId,
        selected.value?.source === 'device' ? sample.at : '', selected.value?.source === 'device' ? 'device' : 'studio'].join(','),
    )
    downloadTextFile(
      `tinyspec-ppfd-${selected.value.id}.csv`,
      ['captured_at,device_timestamp_ms,ppfd_umol_m2_s,accumulated_dli_mol_m2,model_id,calibration_id,elapsed_ms,source', ...rows].join('\n'),
      'text/csv;charset=utf-8',
    )
    return true
  }

  function deleteSelected(): boolean {
    if (!selected.value || selectedId.value === activeId.value) return false
    try {
      localStorage.removeItem(storagePrefix + selectedId.value)
      sessions.value = sessions.value.filter(session => session.id !== selectedId.value)
      selectedId.value = sessions.value[0]?.id ?? ''
      storageError.value = false
      return true
    } catch {
      storageError.value = true
      return false
    }
  }

  const canDelete = computed(() => Boolean(selected.value && selectedId.value !== activeId.value))
  return {
    deleteSelected,
    canDelete,
    sessions,
    selectedId,
    selected,
    intervalMs,
    recording,
    storageError,
    limitReached,
    start,
    stop,
    gap,
    accept,
    exportSelected,
    importDeviceSessions,
  }
}
