// @ts-check
import { defineConfig } from 'astro/config';
import react from '@astrojs/react';
import starlight from '@astrojs/starlight';

const section = (label, directory) => ({ label, items: [{ autogenerate: { directory } }] });

const socialImage = 'https://kerwincarpede.github.io/grab-it/social.png';
const socialImageAlt = 'Grab-it: Capture it. Mark it. Paste it.';

export default defineConfig({
	site: 'https://kerwincarpede.github.io',
	base: '/grab-it/',
	vite: { build: { chunkSizeWarningLimit: 600 } },
	integrations: [
		starlight({
			title: 'Grab-it',
			description: 'Capture it. Mark it. Paste it. The fast, free screenshot tool for Windows, macOS and Linux.',
			head: [
				{ tag: 'meta', attrs: { property: 'og:image', content: socialImage } },
				{ tag: 'meta', attrs: { property: 'og:image:alt', content: socialImageAlt } },
			],
			social: [
				{ icon: 'github', label: 'GitHub', href: 'https://github.com/kerwincarpede/grab-it' },
			],
			editLink: {
				baseUrl: 'https://github.com/kerwincarpede/grab-it/edit/main/src/grab-it-docs/',
			},
			customCss: [
				'@fontsource-variable/instrument-sans',
				'@fontsource-variable/geist-mono',
				'./src/styles/tokens.css',
				'./src/styles/theme.css',
			],
			components: {
				Footer: './src/components/starlight/Footer.astro',
				SiteTitle: './src/components/starlight/SiteTitle.astro',
			},
			expressiveCode: {
				styleOverrides: {
					borderRadius: '0.75rem',
					borderColor: 'var(--gi-hair)',
					codeBackground: 'var(--gi-code-bg)',
				},
			},
			sidebar: [
				section('Get started', 'get-started'),
				section('Capture', 'capture'),
				section('Image editor', 'image-editor'),
				section('Recording', 'recording'),
				section('Video editor', 'video-editor'),
				section('Library', 'library'),
				section('AI', 'ai'),
				section('Reference', 'reference'),
				section('Contribute', 'contribute'),
			],
		}),
		react(),
	],
});
