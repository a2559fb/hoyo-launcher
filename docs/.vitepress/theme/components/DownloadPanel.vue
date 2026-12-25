<script setup lang="ts">
import { ref, computed, onMounted } from 'vue'
import initialRelease from '../../data/release.json'

interface ReleaseAsset {
  name: string
  url: string
  size: number | null
}

interface ReleaseInfo {
  hasRelease: boolean
  version: string
  tag: string | null
  publishedAt: string | null
  releaseUrl: string
  assets: {
    arch: ReleaseAsset | null
    deb: ReleaseAsset | null
    rpm: ReleaseAsset | null
    checksums: ReleaseAsset | null
  }
}

const API_URL = 'https://api.github.com/repos/a2559fb/hoyo-launcher/releases/latest'

const release = ref<ReleaseInfo>(initialRelease as ReleaseInfo)

function formatSize(bytes: number | null | undefined): string {
  if (!bytes || bytes <= 0) return ''
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`
}

function formatDate(iso: string | null): string {
  if (!iso) return ''
  return iso.slice(0, 10)
}

function pickAsset(
  list: Array<{ name?: string; browser_download_url?: string; size?: number }>,
  pred: (name: string) => boolean,
): ReleaseAsset | null {
  const hit = list.find((item) => typeof item.name === 'string' && pred(item.name))
  if (!hit || !hit.name || !hit.browser_download_url) return null
  return {
    name: hit.name,
    url: hit.browser_download_url,
    size: typeof hit.size === 'number' ? hit.size : null,
  }
}

const packages = computed(() => {
  const ver = release.value.version || '0.1.0'
  const archAsset = release.value.assets.arch
  const debAsset = release.value.assets.deb
  const rpmAsset = release.value.assets.rpm

  return [
    {
      id: 'arch',
      distro: 'Arch Linux',
      arch: 'x86_64',
      fileName: archAsset?.name ?? `hoyo-launcher-${ver}-1-x86_64.pkg.tar.zst`,
      size: formatSize(archAsset?.size),
      url: archAsset?.url ?? null,
    },
    {
      id: 'deb',
      distro: 'Debian / Ubuntu',
      arch: 'amd64',
      fileName: debAsset?.name ?? `hoyo-launcher_${ver}-1_amd64.deb`,
      size: formatSize(debAsset?.size),
      url: debAsset?.url ?? null,
    },
    {
      id: 'rpm',
      distro: 'Fedora / RHEL',
      arch: 'x86_64',
      fileName: rpmAsset?.name ?? `hoyo-launcher-${ver}-1.x86_64.rpm`,
      size: formatSize(rpmAsset?.size),
      url: rpmAsset?.url ?? null,
    },
  ]
})

const publishedDate = computed(() => formatDate(release.value.publishedAt))

onMounted(async () => {
  const controller = new AbortController()
  const timer = setTimeout(() => controller.abort(), 5000)
  try {
    const res = await fetch(API_URL, {
      headers: { Accept: 'application/vnd.github+json' },
      signal: controller.signal,
    })
    if (!res.ok) return
    const data = await res.json()
    const tag = typeof data.tag_name === 'string' ? data.tag_name : null
    const list = Array.isArray(data.assets) ? data.assets : []
    release.value = {
      hasRelease: true,
      version: tag ? tag.replace(/^v/, '') : release.value.version,
      tag,
      publishedAt: typeof data.published_at === 'string' ? data.published_at : null,
      releaseUrl: typeof data.html_url === 'string' ? data.html_url : release.value.releaseUrl,
      assets: {
        arch: pickAsset(list, (n) => n.endsWith('.pkg.tar.zst')),
        deb: pickAsset(list, (n) => n.endsWith('.deb')),
        rpm: pickAsset(list, (n) => n.endsWith('.rpm')),
        checksums: pickAsset(list, (n) => n === 'SHA256SUMS'),
      },
    }
  } catch {
    // 离线、限流或暂无 Release 时静默保留构建时快照
  } finally {
    clearTimeout(timer)
  }
})
</script>

<template>
  <div class="dl-section">
    <div class="dl-meta">
      <div class="dl-meta-info">
        <span class="dl-badge">
          {{ release.hasRelease ? (release.tag || `v${release.version}`) : `v${release.version}` }}
        </span>
        <span v-if="release.hasRelease && publishedDate" class="dl-note">
          发布于 {{ publishedDate }}
        </span>
        <span v-else class="dl-note">
          暂无已发布的 GitHub Release
        </span>
      </div>
      <div class="dl-links">
        <a
          v-if="release.assets.checksums"
          :href="release.assets.checksums.url"
          target="_blank"
          rel="noopener noreferrer"
        >SHA256SUMS</a>
        <a
          :href="release.releaseUrl"
          target="_blank"
          rel="noopener noreferrer"
        >GitHub Releases</a>
      </div>
    </div>

    <div class="dl-table-wrap">
      <table class="dl-table">
        <thead>
          <tr>
            <th>发行版</th>
            <th>架构</th>
            <th>安装包</th>
            <th>下载</th>
          </tr>
        </thead>
        <tbody>
          <tr v-for="pkg in packages" :key="pkg.id">
            <td class="dl-nowrap">{{ pkg.distro }}</td>
            <td class="dl-nowrap">{{ pkg.arch }}</td>
            <td><code>{{ pkg.fileName }}</code></td>
            <td class="dl-nowrap">
              <a
                v-if="pkg.url"
                :href="pkg.url"
                target="_blank"
                rel="noopener noreferrer"
              >下载<span v-if="pkg.size"> ({{ pkg.size }})</span></a>
              <span v-else class="dl-pending">待发布</span>
            </td>
          </tr>
        </tbody>
      </table>
    </div>

    <ul class="dl-mobile-list">
      <li v-for="pkg in packages" :key="pkg.id" class="dl-mobile-item">
        <div class="dl-mobile-head">
          <div class="dl-mobile-title">
            <strong>{{ pkg.distro }}</strong>
            <span class="dl-mobile-arch">{{ pkg.arch }}</span>
          </div>
          <a
            v-if="pkg.url"
            class="dl-mobile-action dl-nowrap"
            :href="pkg.url"
            target="_blank"
            rel="noopener noreferrer"
          >下载<span v-if="pkg.size"> ({{ pkg.size }})</span></a>
          <span v-else class="dl-pending dl-nowrap">待发布</span>
        </div>
        <div class="dl-mobile-file">
          <code>{{ pkg.fileName }}</code>
        </div>
      </li>
    </ul>
  </div>
</template>
