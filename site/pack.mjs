// Run from the repository root. Index the STL triangles at 0.01 mm resolution.
// Each part has two 32-bit counts, signed xyz triples and unsigned indices.
import { readFileSync, writeFileSync, readdirSync, copyFileSync } from 'node:fs'
const root = 'hardware/stl/'
const parts = ['case','lid','turntable','head','mic_cover','bridge','stand','bracket']
const chunks = []
for (const part of parts) {
  const mesh = readFileSync(root + readdirSync(root).find(f => f.includes(part)))
  const vertices = new Map(), points = [], indices = []
  const faces = mesh.readUInt32LE(80)
  if (mesh.length !== 84 + 50 * faces) throw Error(part)
  for (let i = 0; i < faces; i++) {
    for (let k = 0; k < 3; k++) {
      const offset = 96 + i * 50 + k * 12
      const xyz = [0,4,8].map(n => Math.round(mesh.readFloatLE(offset+n) * 100))
      const id = xyz.join(',')
      if (!vertices.has(id)) {
        vertices.set(id, vertices.size)
        points.push(...xyz)
      }
      indices.push(vertices.get(id))
    }
  }
  if (vertices.size > 65535) throw Error(part)
  for (const list of [new Uint32Array([vertices.size,indices.length]),
                      new Int16Array(points), new Uint16Array(indices)]) {
    chunks.push(Buffer.from(list.buffer))
  }
}
writeFileSync('site/assets/parts.bin', Buffer.concat(chunks))
for (const name of ['aryan-with-kepler','kepler-assembled']) {
  copyFileSync('docs/images/photos/'+name+'.jpg', 'site/assets/'+name+'.jpg')
}
