import {
  downloadPlantRecordsNative,
  onRecorderDownloadProgress,
  requestManagement,
} from './desktop'

export interface DevicePlantSample {
  sessionId: number
  elapsedMs: number
  timestampMs: number
  ppfd: number
  dose: number
  modelId: number
  calibrationId: number
}

export interface PlantRecorderStatus {
  records: number
  capacity: number
  retentionSeconds: number
  batches: number
  lastError: number
}

export function decodePlantRecorderPage(data: DataView) {
  if (data.byteLength !== 364) throw new Error('Invalid PPFD recorder page length')
  const word = (i: number) => data.getUint32(i * 4, true)
  const count = word(12)
  if (word(0) !== 60 || word(1) !== 1 || count > 8 || word(11) > 1 || (count && (word(16) !== 60 || word(17) !== 0))) {
    throw new Error('Invalid PPFD recorder page header')
  }
  const samples: DevicePlantSample[] = []
  for (let i = 0; i < count; i++) {
    const offset = 76 + i * 36
    const field = (index: number) => data.getUint32(offset + index * 4, true)
    samples.push({
      sessionId: word(14),
      elapsedMs: field(0) * 1000,
      timestampMs: (word(15) + i * word(16) * 1000) >>> 0,
      ppfd: field(1) / 1000,
      dose: (field(2) + field(3) * 2 ** 32) / 1e6,
      modelId: field(4),
      calibrationId: field(5),
    })
  }
  return {
    samples,
    total: word(3),
    capacity: word(5),
    retentionSeconds: word(8),
    batches: word(2),
    lastError: data.getInt32(13 * 4, true),
    nextBatch: word(9),
    nextRow: word(10),
    done: Boolean(word(11)),
  }
}

export async function readDevicePlantStatus(deviceId: string, serial: string): Promise<PlantRecorderStatus> {
  const data = await requestManagement({ action: 'plantReadPage', deviceId, serial, batch: 0, row: 0 })
  const page = decodePlantRecorderPage(data)
  return {
    records: page.total,
    capacity: page.capacity,
    retentionSeconds: page.retentionSeconds,
    batches: page.batches,
    lastError: page.lastError,
  }
}

export async function readDevicePlantSessions(
  deviceId: string,
  serial: string,
  active: () => boolean,
  onStatus?: (status: PlantRecorderStatus) => void,
  onProgress?: (loaded: number, total: number) => void,
) {
  if (typeof downloadPlantRecordsNative === 'function') {
    const unlisten = typeof onRecorderDownloadProgress === 'function'
      ? await onRecorderDownloadProgress((progress) => {
          if (progress.kind === 'plant' && active()) {
            onProgress?.(progress.loaded, progress.total)
          }
        })
      : () => {}
    try {
      const nativeResult = await downloadPlantRecordsNative(deviceId, serial)
      if (nativeResult) {
        if (!active()) return null
        onStatus?.(nativeResult.status)
        onProgress?.(nativeResult.samples.length, nativeResult.status.records)
        const sessions = new Map<number, DevicePlantSample[]>()
        for (const sample of nativeResult.samples) {
          const samples = sessions.get(sample.sessionId) ?? []
          const previous = samples.at(-1)
          if (previous && (sample.elapsedMs <= previous.elapsedMs || sample.dose < previous.dose)) {
            throw new Error('Invalid PPFD recording sequence')
          }
          samples.push(sample)
          sessions.set(sample.sessionId, samples)
        }
        return sessions
      }
    } finally {
      unlisten()
    }
  }

  const sessions = new Map<number, DevicePlantSample[]>()
  let batch = 0
  let row = 0
  let expected: number | undefined
  let count = 0
  while (active()) {
    const data = await requestManagement({ action: 'plantReadPage', deviceId, serial, batch, row })
    if (!active()) return null
    const page = decodePlantRecorderPage(data)
    if (expected === undefined) {
      expected = page.total
      onStatus?.({
        records: page.total,
        capacity: page.capacity,
        retentionSeconds: page.retentionSeconds,
        batches: page.batches,
        lastError: page.lastError,
      })
    }
    if (page.total !== expected) throw new Error('PPFD records changed during download')
    for (const sample of page.samples) {
      const samples = sessions.get(sample.sessionId) ?? []
      const previous = samples.at(-1)
      if (previous && (sample.elapsedMs <= previous.elapsedMs || sample.dose < previous.dose)) {
        throw new Error('Invalid PPFD recording sequence')
      }
      samples.push(sample)
      sessions.set(sample.sessionId, samples)
    }
    count += page.samples.length
    onProgress?.(count, expected)
    if (count > expected) throw new Error('PPFD records changed during download')
    if (page.done) {
      if (count !== expected) throw new Error('Incomplete PPFD recorder download')
      return sessions
    }
    if (!page.samples.length || (batch === page.nextBatch && row === page.nextRow)) {
      throw new Error('PPFD recorder cursor did not advance')
    }
    batch = page.nextBatch
    row = page.nextRow
  }
  return null
}
