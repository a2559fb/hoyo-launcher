# HoYo Launcher 网站

本分支（`website`）为独立孤立分支，仅存放 [HoYo Launcher](https://github.com/a2559fb/hoyo-launcher) 的 VitePress 静态站点与 GitHub Pages 部署工作流，不与 `main` 分支源码混杂。

- 站点地址：`https://a2559fb.github.io/hoyo-launcher/`
- 源码仓库：[`main` 分支](https://github.com/a2559fb/hoyo-launcher/tree/main)

## 本地命令

要求 Node.js 18+（CI 使用 Node 22 LTS）。

```bash
npm install
npm run sync:release   # 可选：同步最新 GitHub Release 元数据
npm run docs:dev       # 本地开发预览
npm run docs:build     # 构建静态产物至 docs/.vitepress/dist
npm run docs:preview   # 预览构建产物
```

## GitHub Release 同步机制

下载页（`/download`）通过两层机制与 GitHub Releases 保持同步：

1. **客户端实时拉取**：页面加载后请求 GitHub Releases API（`releases/latest`），有新版本时立即展示最新包链接、体积与安装命令；离线或尚无 Release 时回退至内置快照。
2. **构建时同步**：CI 在执行 `docs:build` 前运行 `npm run sync:release`，将最新 Release 信息写入 `docs/.vitepress/data/release.json`。工作流支持 `push`（`website` 分支）、`workflow_dispatch` 以及 `repository_dispatch`（事件类型 `release-published`）。

> 如需在每次发版后立即刷新构建快照，可在 `main` 分支的 `release.yml` 结尾调用 GitHub API 发送 `release-published` 事件（或手动触发本工作流）。

## GitHub Pages 配置

1. 推送分支：`git push -u origin website`。
2. 在仓库 **Settings → Pages → Build and deployment → Source** 中选择 **GitHub Actions**。
3. 在 **Settings → Environments → `github-pages` → Deployment branches and tags** 中允许 `website` 分支部署。

## 目录结构

```text
.
├── .github/workflows/deploy.yml
├── docs/
│   ├── .vitepress/
│   │   ├── config.mts
│   │   ├── data/release.json
│   │   └── theme/
│   │       ├── components/DownloadPanel.vue
│   │       ├── custom.css
│   │       └── index.ts
│   ├── public/logo.svg
│   ├── index.md
│   ├── download.md
│   └── docs/
├── scripts/sync-release.mjs
└── package.json
```
