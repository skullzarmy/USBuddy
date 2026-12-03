import { defineConfig } from 'vitepress';
import siteMeta from '../.generated/site-meta.json' with { type: 'json' };

export default defineConfig({
  base: '/USBuddy/',
  title: 'USBuddy',
  description: 'Portable local AI on an exFAT USB stick for desktop chat, coding assistants, Home Assistant voice, and offline meeting notes.',
  appearance: 'dark',
  lastUpdated: false,
  cleanUrls: true,
  head: [
    ['link', { rel: 'icon', type: 'image/png', href: '/USBuddy/icon.png' }],
  ],
  themeConfig: {
    logo: '/icon.png',
    siteTitle: 'USBuddy',
    nav: [
      { text: 'Get Started', link: '/docs/getting-started' },
      { text: 'Catalog', link: '/catalog' },
      {
        text: 'Use Cases',
        items: [
          { text: 'Chat on the Go', link: '/docs/chat-on-the-go' },
          { text: 'Home Assistant (Experimental)', link: '/docs/home-assistant' },
          { text: 'Editor Bridge & MCP', link: '/docs/editor-integration' },
          { text: 'Mimir Meetings', link: '/docs/mimir-meetings' },
        ],
      },
      { text: 'Architecture', link: '/docs/architecture' },
      { text: `v${siteMeta.version}`, link: 'https://github.com/skullzarmy/USBuddy/releases' },
    ],
    sidebar: [
      {
        text: 'Start Here',
        items: [
          { text: 'Getting Started', link: '/docs/getting-started' },
          { text: 'Model & Voice Catalog', link: '/catalog' },
        ],
      },
      {
        text: 'Use Cases',
        items: [
          { text: 'Portable Chat on the Go', link: '/docs/chat-on-the-go' },
          { text: 'Home Assistant (Experimental)', link: '/docs/home-assistant' },
          { text: 'Editor Bridge & Local MCP', link: '/docs/editor-integration' },
          { text: 'Offline Meeting Notes (Mimir)', link: '/docs/mimir-meetings' },
        ],
      },
      {
        text: 'Design & Security',
        items: [
          { text: 'Architecture', link: '/docs/architecture' },
          { text: 'Host Footprint', link: '/docs/footprint' },
          { text: 'Verification & Supply Chain', link: '/docs/verification' },
          { text: 'Catalog Specification', link: '/docs/catalog-spec' },
        ],
      },
      {
        text: 'Project & Community',
        items: [
          { text: 'Contributing', link: '/docs/contributing' },
          { text: 'Security Policy', link: '/docs/security' },
        ],
      },
    ],
    search: {
      provider: 'local',
    },
    socialLinks: [
      { icon: 'github', link: 'https://github.com/skullzarmy/USBuddy' },
    ],
    editLink: {
      pattern: ({ filePath }) => {
        if (filePath.startsWith('docs/')) {
          const slug = filePath.replace(/^docs\//, '').replace(/\.md$/, '');
          if (slug === 'contributing' || slug === 'security') {
            return `https://github.com/skullzarmy/USBuddy/edit/main/${slug.toUpperCase()}.md`;
          }
          return `https://github.com/skullzarmy/USBuddy/edit/main/docs/${slug.toUpperCase()}.md`;
        }
        return `https://github.com/skullzarmy/USBuddy/edit/main/site/src/${filePath}`;
      },
      text: 'Edit this page on GitHub',
    },
    footer: {
      message: 'Released under the Apache-2.0 License.',
      copyright: 'USBuddy contributors',
    },
  },
});
