/**
 * CIE 1931 2° spectral locus, 380–780 nm in 5 nm steps, xy × 10,000.
 * The same 81 coordinates used by firmware dad802b, spectrum_display.c.
 * Derived from Colour's color-matching functions.
 *
 * Copyright 2013 Colour Developers
 *
 * Redistribution and use in source and binary forms, with or without modification, are permitted provided that the following conditions are met:
 *
 * 1. Redistributions of source code must retain the above copyright notice, this list of conditions and the following disclaimer.
 *
 * 2. Redistributions in binary form must reproduce the above copyright notice, this list of conditions and the following disclaimer in the documentation and/or other materials provided with the distribution.
 *
 * 3. Neither the name of the copyright holder nor the names of its contributors may be used to endorse or promote products derived from this software without specific prior written permission.
 *
 * THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS “AS IS” AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE
 */
const coordinates: [number, number][] = [
  [1741, 50], [1740, 50], [1738, 49], [1736, 49], [1733, 48],
  [1730, 48], [1726, 48], [1721, 48], [1714, 51], [1703, 58],
  [1689, 69], [1669, 86], [1644, 109], [1611, 138], [1566, 177],
  [1510, 227], [1440, 297], [1355, 399], [1241, 578], [1096, 868],
  [913, 1327], [687, 2007], [454, 2950], [235, 4127], [82, 5384],
  [39, 6548], [139, 7502], [389, 8120], [743, 8338], [1142, 8262],
  [1547, 8059], [1929, 7816], [2296, 7543], [2658, 7243], [3016, 6923],
  [3374, 6588], [3731, 6245], [4087, 5896], [4441, 5547], [4788, 5202],
  [5125, 4866], [5448, 4544], [5752, 4242], [6029, 3965], [6270, 3725],
  [6482, 3514], [6658, 3340], [6801, 3197], [6915, 3083], [7006, 2993],
  [7079, 2920], [7140, 2859], [7190, 2809], [7230, 2769], [7260, 2740],
  [7283, 2717], [7300, 2700], [7311, 2689], [7320, 2680], [7327, 2673],
  [7334, 2666], [7340, 2660], [7344, 2656], [7346, 2654], [7347, 2653],
  [7347, 2653], [7347, 2653], [7347, 2653], [7347, 2653], [7347, 2653],
  [7347, 2653], [7347, 2653], [7347, 2653], [7347, 2653], [7347, 2653],
  [7347, 2653], [7347, 2653], [7347, 2653], [7347, 2653], [7347, 2653],
  [7347, 2653],
]

export const chromaticityLocus: [number, number][] = [...coordinates, coordinates[0]]
  .map(([x, y]) => [x / 10_000, y / 10_000])

export const chromaticityAxisMax = 0.9

export const srgbGamutTriangle: [number, number][] = [
  [0.64, 0.33],
  [0.30, 0.60],
  [0.15, 0.06],
  [0.64, 0.33],
]

export const d65WhitePoint: [number, number] = [0.3127, 0.3290]

/** Approximate CIE 1931 (x, y) on the Planckian locus via Kang et al. (2002). */
export function planckianPoint(kelvin: number): [number, number] {
  const t = Math.max(1667, Math.min(25000, kelvin))
  const t2 = t * t
  const t3 = t2 * t
  const x = t <= 4000
    ? -0.2661239e9 / t3 - 0.2343589e6 / t2 + 0.8776956e3 / t + 0.179910
    : -3.0258469e9 / t3 + 2.1070379e6 / t2 + 0.2226347e3 / t + 0.240390
  const x2 = x * x
  const x3 = x2 * x
  let y: number
  if (t <= 2222) {
    y = -1.1063814 * x3 - 1.34811020 * x2 + 2.18555832 * x - 0.20219683
  } else if (t <= 4000) {
    y = -0.9549476 * x3 - 1.37418593 * x2 + 2.09137015 * x - 0.16748867
  } else {
    y = 3.0817580 * x3 - 5.87338670 * x2 + 3.75112997 * x - 0.37001483
  }
  return [x, y]
}

const planckianTemps = [
  1800, 2000, 2200, 2500, 2700, 3000, 3500, 4000, 4500, 5000, 5500, 6000, 6500, 7500, 9000, 12000, 18000,
]

export const planckianLocus: [number, number][] = planckianTemps.map(planckianPoint)

/** Standard illustrative sRGB swatches for CIE Test Color Samples R1–R14. */
export const criSampleSwatches = [
  '#d88e8b', // R1 Light greyish red
  '#bfa26d', // R2 Dark greyish yellow
  '#8b9e59', // R3 Strong yellow green
  '#549c79', // R4 Moderate yellowish green
  '#5d9ea3', // R5 Light bluish green
  '#6a8db8', // R6 Light blue
  '#8f7fb3', // R7 Light violet
  '#b97ca8', // R8 Light reddish purple
  '#c9383c', // R9 Strong red
  '#d7b83c', // R10 Strong yellow
  '#3e8f61', // R11 Strong green
  '#2d5ca8', // R12 Strong blue
  '#dfaf97', // R13 Light yellowish pink (skin)
  '#657b45', // R14 Moderate olive green (leaf)
]

let colorField: HTMLCanvasElement | undefined

function displayChannel(linear: number) {
  return 255 * (linear <= 0.0031308 ? 12.92 * linear : 1.055 * linear ** (1 / 2.4) - 0.055)
}

export function xyToCssColor(x: number, y: number): string {
  if (!Number.isFinite(x) || !Number.isFinite(y) || y <= 0.001) return 'transparent'
  const z = 1 - x - y
  const r = Math.max(0, 3.2406 * x - 1.5372 * y - 0.4986 * z)
  const g = Math.max(0, -0.9689 * x + 1.8758 * y + 0.0415 * z)
  const b = Math.max(0, 0.0557 * x - 0.2040 * y + 1.0570 * z)
  const peak = Math.max(r, g, b, 1e-6)
  const sr = Math.round(Math.min(255, Math.max(0, displayChannel(r / peak))))
  const sg = Math.round(Math.min(255, Math.max(0, displayChannel(g / peak))))
  const sb = Math.round(Math.min(255, Math.max(0, displayChannel(b / peak))))
  return `rgb(${sr}, ${sg}, ${sb})`
}

export function chromaticityColorField() {
  if (colorField) return colorField
  const size = 440
  const canvas = document.createElement('canvas')
  canvas.width = canvas.height = size
  const ctx = canvas.getContext('2d')
  if (!ctx) return undefined

  const pixels = ctx.createImageData(size, size)
  for (let row = 0; row < size; row++) {
    const y = (1 - (row + 0.5) / size) * chromaticityAxisMax
    let left = chromaticityAxisMax
    let right = 0
    for (let i = 1; i < chromaticityLocus.length; i++) {
      const [ax, ay] = chromaticityLocus[i - 1]
      const [bx, by] = chromaticityLocus[i]
      if ((ay > y) === (by > y)) continue
      const x = ax + (bx - ax) * (y - ay) / (by - ay)
      left = Math.min(left, x)
      right = Math.max(right, x)
    }

    const first = Math.ceil(left / chromaticityAxisMax * size - 0.5)
    const end = Math.ceil(right / chromaticityAxisMax * size - 0.5)
    for (let column = first; column < end; column++) {
      const x = (column + 0.5) / size * chromaticityAxisMax
      const z = 1 - x - y
      const r = Math.max(0, 3.2406 * x - 1.5372 * y - 0.4986 * z)
      const g = Math.max(0, -0.9689 * x + 1.8758 * y + 0.0415 * z)
      const b = Math.max(0, 0.0557 * x - 0.2040 * y + 1.0570 * z)
      const peak = Math.max(r, g, b)
      const offset = (row * size + column) * 4
      pixels.data[offset] = displayChannel(r / peak)
      pixels.data[offset + 1] = displayChannel(g / peak)
      pixels.data[offset + 2] = displayChannel(b / peak)
      pixels.data[offset + 3] = 255
    }
  }
  ctx.putImageData(pixels, 0, 0)
  colorField = canvas
  return canvas
}
