/** Verify the public reference snapshots and the two reading paths offline. */
import assert from 'node:assert/strict'
import { readFile, readdir } from 'node:fs/promises'
import { dirname, resolve, relative } from 'node:path'
import { fileURLToPath } from 'node:url'
import { Parser } from '@dbml/core'

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..')
const schema = JSON.parse(await readFile(resolve(root, 'public/openapi.json'), 'utf8'))
const manifest = await readFile(resolve(root, '../Cargo.toml'), 'utf8')
const workspace = manifest.split(/^\[workspace\.package\]\s*$/m)[1]?.split(/^\[/m)[0]
const version = workspace?.match(/^version\s*=\s*"([^"]+)"/m)?.[1]
assert(version, 'Missing workspace.package.version in Cargo.toml')
assert.equal(schema.info.version, version, 'OpenAPI/workspace version differs')

// Normalize numeric examples and placeholder names to a single route key.
function routeKey(method, path) {
  const shape = path.replace(/\/(?:\d+|\{[^}]+\})(?=\/|$)/g, '/:id')
  return `${method.toUpperCase()} ${shape}`
}

const routes = new Set()
const identities = new Set()
let operations = 0
for (const [path, methods] of Object.entries(schema.paths)) {
  assert(path.startsWith('/api/v1/'), `Unversioned API path: ${path}`)
  for (const [method, operation] of Object.entries(methods)) {
    routes.add(routeKey(method, path))
    assert(operation.operationId, `Missing operationId: ${path}`)
    assert(!identities.has(operation.operationId), 'Duplicate operationId')
    identities.add(operation.operationId)
    operations++
  }
}

// The current parser supports checks and descending indexes; the legacy
// 'dbml' parser does not implement those parts of the DBML specification.
const database = Parser.parse(await readFile(resolve(root, 'database.dbml'), 'utf8'), 'dbmlv2')
assert(database.schemas.some((schema) => schema.tables.length > 0))

// Missing include regions can leave an empty space in a published guide.
const examples = await readFile(resolve(root, '.vitepress/config-examples.md'), 'utf8')
const regions = new Set([...examples.matchAll(/^<!-- #region ([\w-]+) -->$/gm)]
  .map((match) => match[1]))

/** Return article paths, independent of traversal order or locale prefix. */
async function articles(directory) {
  const paths = []
  for (const entry of await readdir(directory, { withFileTypes: true })) {
    const path = resolve(directory, entry.name)
    if (entry.isDirectory()) paths.push(...await articles(path))
    else if (entry.name.endsWith('.md')) {
      const source = await readFile(path, 'utf8')
      assert(source.trim().length > 200, `Empty or placeholder article: ${path}`)
      for (const [, id] of source.matchAll(/config-examples\.md#([\w-]+)\s*-->/g)) {
        assert(regions.has(id), `Unknown settings example in ${path}: ${id}`)
      }
      const endpoint = /`(GET|POST|PUT|DELETE|PATCH) (\/api\/v1\/[\w{}/-]+)/g
      for (const [, method, route] of source.matchAll(endpoint)) {
        assert(routes.has(routeKey(method, route)),
          `Unknown operation in ${path}: ${method} ${route}`)
      }
      paths.push(path)
    }
  }
  return paths
}
for (const folder of ['guide', 'clients', 'reference']) {
  const en = resolve(root, folder)
  const ru = resolve(root, 'ru', folder)
  assert.deepEqual((await articles(en)).map((p) => relative(en, p)).sort(),
    (await articles(ru)).map((p) => relative(ru, p)).sort(),
    `Missing translation in ${folder}`)
}
console.log(`Reference valid: ${operations} operations, DBML, bilingual articles`)
