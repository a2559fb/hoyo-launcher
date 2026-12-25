import { defineConfig } from 'vitepress'

export default defineConfig({
  base: '/hoyo-launcher/',
  lang: 'zh-CN',
  title: 'HoYo Launcher',
  description: '面向 Linux 的原生米哈游游戏启动器（Rust + GTK4 / libadwaita）',
  cleanUrls: true,
  lastUpdated: true,

  head: [
    ['link', { rel: 'icon', type: 'image/svg+xml', href: '/hoyo-launcher/logo.svg' }],
    ['meta', { name: 'theme-color', content: '#3584e4' }],
    ['meta', { property: 'og:type', content: 'website' }],
    ['meta', { property: 'og:title', content: 'HoYo Launcher' }],
    ['meta', { property: 'og:description', content: '面向 Linux 的原生米哈游游戏启动器，基于 Rust + GTK4 / libadwaita 与 dwproton + umu-launcher。' }],
  ],

  themeConfig: {
    logo: '/logo.svg',
    siteTitle: 'HoYo Launcher',

    nav: [
      { text: '下载', link: '/download', activeMatch: '^/download' },
      { text: '文档', link: '/docs/getting-started', activeMatch: '^/docs/' },
    ],

    sidebar: {
      '/docs/': [
        {
          text: '使用指南',
          items: [
            { text: '快速开始', link: '/docs/getting-started' },
            { text: '日常使用', link: '/docs/usage' },
            { text: '游戏特性', link: '/docs/game-features' },
            { text: '常见问题', link: '/docs/faq' },
          ],
        },
        {
          text: '模块化与扩展',
          items: [
            { text: '支持体系', link: '/docs/extend-overview' },
            { text: 'TOML 配置', link: '/docs/toml-config' },
            { text: '外部插件', link: '/docs/plugins' },
            { text: 'Rust SDK', link: '/docs/rust-sdk' },
          ],
        },
        {
          text: '架构与开发',
          items: [
            { text: '架构设计', link: '/docs/architecture' },
            { text: '开发规范', link: '/docs/development' },
          ],
        },
      ],
    },

    socialLinks: [
      { icon: 'github', link: 'https://github.com/a2559fb/hoyo-launcher' },
    ],

    search: {
      provider: 'local',
      options: {
        translations: {
          button: {
            buttonText: '搜索',
            buttonAriaLabel: '搜索文档',
          },
          modal: {
            noResultsText: '无匹配结果',
            resetButtonTitle: '清除查询',
            footer: {
              selectText: '选择',
              navigateText: '切换',
              closeText: '关闭',
            },
          },
        },
      },
    },

    editLink: {
      pattern: 'https://github.com/a2559fb/hoyo-launcher/edit/website/docs/:path',
      text: '在 GitHub 上编辑',
    },

    outline: {
      level: [2, 3],
      label: '本页目录',
    },

    docFooter: {
      prev: '上一页',
      next: '下一页',
    },

    lastUpdated: {
      text: '更新于',
      formatOptions: {
        dateStyle: 'short',
        timeStyle: 'short',
      },
    },

    darkModeSwitchLabel: '外观',
    lightModeSwitchTitle: '切换至浅色模式',
    darkModeSwitchTitle: '切换至深色模式',
    sidebarMenuLabel: '菜单',
    returnToTopLabel: '返回顶部',
    langMenuLabel: '语言',

    notFound: {
      title: '页面未找到',
      quote: '访问的页面不存在或已移动。',
      linkLabel: '返回首页',
      linkText: '返回首页',
    },

    footer: {
      message: 'GPL-3.0-or-later',
      copyright: 'HoYo Launcher',
    },
  },
})
