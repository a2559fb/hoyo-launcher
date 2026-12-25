import { writeFileSync, existsSync, mkdirSync } from 'node:fs'
import path from 'node:path'

const REPO = 'a2559fb/hoyo-launcher'
const API_URL = `https://api.github.com/repos/${REPO}/releases/latest`
const OUT_FILE = path.resolve('docs/.vitepress/data/release.json')

const DEFAULT_RELEASE = {
  hasRelease: false,
  version: '0.1.0',
  tag: null,
  publishedAt: null,
  releaseUrl: `https://github.com/${REPO}/releases`,
  assets: {
    arch: null,
    deb: null,
    rpm: null,
    checksums: null,
  },
}

function writeSnapshot(data) {
  mkdirSync(path.dirname(OUT_FILE), { recursive: true })
  writeFileSync(OUT_FILE, `${JSON.stringify(data, null, 2)}\n`, 'utf8')
}

function pickAsset(assets, matcher) {
  const hit = assets.find(matcher)
  if (!hit) return null
  return {
    name: hit.name,
    url: hit.browser_download_url,
    size: typeof hit.size === 'number' ? hit.size : null,
  }
}

async function main() {
  const headers = {
    Accept: 'application/vnd.github+json',
    'User-Agent': 'hoyo-launcher-docs',
  }
  if (process.env.GITHUB_TOKEN) {
    headers.Authorization = `Bearer ${process.env.GITHUB_TOKEN}`
  }

  try {
    const res = await fetch(API_URL, { headers, signal: AbortSignal.timeout(10000) })
    if (res.status === 404) {
      writeSnapshot(DEFAULT_RELEASE)
      console.log('[sync-release] No published GitHub Release yet; kept default snapshot.')
      return
    }
    if (!res.ok) {
      console.warn(`[sync-release] GitHub API returned HTTP ${res.status}; kept existing snapshot.`)
      if (!existsSync(OUT_FILE)) writeSnapshot(DEFAULT_RELEASE)
      return
    }

    const data = await res.json()
    const tag = typeof data.tag_name === 'string' ? data.tag_name : null
    const version = tag ? tag.replace(/^v/, '') : DEFAULT_RELEASE.version
    const list = Array.isArray(data.assets) ? data.assets : []

    const snapshot = {
      hasRelease: true,
      version,
      tag,
      publishedAt: typeof data.published_at === 'string' ? data.published_at : null,
      releaseUrl: typeof data.html_url === 'string' ? data.html_url : DEFAULT_RELEASE.releaseUrl,
      assets: {
        arch: pickAsset(list, (a) => a.name?.endsWith('.pkg.tar.zst')),
        deb: pickAsset(list, (a) => a.name?.endsWith('.deb')),
        rpm: pickAsset(list, (a) => a.name?.endsWith('.rpm')),
        checksums: pickAsset(list, (a) => a.name === 'SHA256SUMS'),
      },
    }

    writeSnapshot(snapshot)
    console.log(`[sync-release] Synced release ${tag ?? version}.`)
  } catch (err) {
    const msg = err instanceof Error ? err.message : String(err)
    console.warn(`[sync-release] Offline or request failed (${msg}); kept existing snapshot.`)
    if (!existsSync(OUT_FILE)) writeSnapshot(DEFAULT_RELEASE)
  }
}

main()
