// Validate listing copy on any platform. Optionally assemble original PNGs captured from the installed lab package.
import { readFileSync, readdirSync, mkdirSync, writeFileSync, copyFileSync } from 'node:fs'
import { resolve, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { strict as assert } from 'node:assert'
import { writeGallery } from './gallery.mjs'
import { createHash } from 'node:crypto'

const root = fileURLToPath(new URL('../../../../', import.meta.url))
const source = join(root, 'docs/store/windows/listings.json')
const data = JSON.parse(readFileSync(source, 'utf8'))
const locales = readdirSync(join(root, 'apps/desktop/native/src/player/locale'))
  .filter(file => file.endsWith('.json')).map(file => file.slice(0, -5)).sort()
assert.deepEqual(Object.keys(data.locales).sort(), locales)
const shots = ['main', 'captions', 'queue', 'modes']
const [, , captures, destination, ...extra] = process.argv
assert(!extra.length && !!captures === !!destination, 'Usage: node listings.mjs [screenshots output-directory]')
function field(s, n) {
  assert(typeof s === 'string' && s.trim() && s === s.trim() && s.length <= n && !/[\0\r\ufffd]/.test(s), String(s))
}
function png(path, width, height) {
  const bytes = readFileSync(path)
  assert.equal(bytes.subarray(0, 8).toString('hex'), '89504e470d0a1a0a', path)
  const size = [bytes.readUInt32BE(16), bytes.readUInt32BE(20)]
  if (width) assert.deepEqual(size, [width, height], path)
  else assert(size[0] >= 1366 && size[1] >= 768 && size[0] <= 3840 && size[1] <= 2160, path)
  return { size, digest: createHash('sha256').update(bytes).digest('hex') }
}

const checked = []
for (const locale of locales) {
  const {shortDescription, description, features, captions} = data.locales[locale]
  const title = data.names[locale] ?? data.names['en-US']
  field(title, 50)
  field(shortDescription, 270)
  field(description.join('\n\n'), 10000)
  assert(features.length > 0 && features.length <= 20)
  assert.equal(captions.length, shots.length)
  for (const s of [...captions, ...features]) field(s, 200)
  if (!destination) continue
  const dir = join(resolve(destination), 'Store', locale)
  mkdirSync(dir, {recursive: true})
  const files = {}
  for (const [i, key] of shots.entries()) {
    const path = join(captures, locale + '-' + key + '.png')
    const target = '0' + (i + 1) + '-' + key + '.png'
    const {size, digest} = png(path)
    assert(!checked.some(o => o.locale === locale && o.digest === digest), path + ' duplicates another shot')
    assert(!checked.some(o => o.size.join() !== size.join()), 'Inconsistent screen dimensions')
    files[target] = captions[i]
    checked.push({locale, target, size, digest})
  }
  for (const [i, target] of Object.keys(files).entries()) {
    copyFileSync(join(captures, locale + '-' + shots[i] + '.png'), join(dir, target))
  }
  const fields = {
    title, shortDescription, description:description.join('\n\n'), features,
    captions:files, support:data.support, website:data.website
  }
  writeFileSync(join(dir, 'listing.json'), JSON.stringify(fields, null, 2) + '\n')
  writeFileSync(join(dir, 'listing.txt'), [title, shortDescription, fields.description,
    features.join('\n'), Object.entries(files).map(([k, v]) => k+'\n'+v).join('\n\n'),
    fields.website, fields.support].join('\n\n') + '\n')
}
if (destination) {
  const shared = join(resolve(destination), 'Store', 'Shared')
  png(join(shared, 'SuperHero.png'), 1920, 1080)
  png(join(shared, 'AppTile.png'), 300, 300)
  for (const lang of Object.keys(data.names)) png(join(destination, 'Campaign', lang+'.png'), 1920, 1080)
  writeGallery(destination, data)
  writeFileSync(join(destination, 'capture-manifest.json'), JSON.stringify(checked, null, 2)+'\n')
}
console.log(`Checked ${locales.length} listings and ${checked.length} screenshots.`)
