import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'

export interface ApiOperation {
  id: string
  method: string
  path: string
  summary: string
  permission: 'public' | 'authenticated' | 'admin' | 'share' | 'ticket'
    | 'session' | 'adminSession' | 'browser' | 'token'
}
export interface ApiGroup {
  name: string
  description: string
  operations: ApiOperation[]
}
export declare const data: ApiGroup[]

interface Operation {
  operationId: string
  summary?: string
  tags?: string[]
  security?: Record<string, string[]>[]
}
interface Schema {
  tags: { name: string; description?: string }[]
  paths: Record<string, Record<string, Operation>>
}
const file = fileURLToPath(new URL('../public/openapi.json', import.meta.url))

/** The OpenAPI bearer scheme covers both sessions and personal keys.
 * Account maintenance has stricter requirements than ordinary bearer access.
 */
function access(
  path: string, method: string, tag: string, operation: Operation,
): ApiOperation['permission'] {
  if (path.startsWith('/api/v1/public/shares/')) return 'share'
  if (path.startsWith('/api/v1/users') && (method !== 'get' || path.includes('/keys'))) {
    return 'adminSession'
  }
  if (path === '/api/v1/auth/session' && method !== 'post') return 'browser'
  if (path === '/api/v1/auth/token' && method === 'delete') return 'token'
  if (/^\/api\/v1\/me\/(profile|password|keys)(\/|$)/.test(path)) {
    return 'session'
  }
  if (tag.startsWith('Admin:')) return 'admin'
  if (operation.security?.some(rule => 'media_ticket' in rule)) return 'ticket'
  return operation.security?.length ? 'authenticated' : 'public'
}

export default {
  watch: [file],
  load(): ApiGroup[] {
    const schema = JSON.parse(readFileSync(file, 'utf8')) as Schema
    return schema.tags.map((tag) => ({
      name: tag.name,
      description: tag.description ?? '',
      operations: Object.entries(schema.paths).flatMap(([path, operations]) =>
        Object.entries(operations)
          .filter(([, operation]) => operation.tags?.includes(tag.name))
          .map(([method, operation]) => ({
            id: operation.operationId,
            method: method.toUpperCase(), path,
            summary: operation.summary?.replace(/\s+/g, ' ') ?? '',
            permission: access(path, method, tag.name, operation),
          }))),
    })).filter((group) => group.operations.length > 0)
  },
}
