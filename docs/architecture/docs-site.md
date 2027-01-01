# Docs site, landing page and animations

The Starlight site in `src/grab-it-docs/`, its landing page, and the generated animations it shares with the README. `docs.yml` publishes it to <https://kerwincarpede.github.io/grab-it/>, so every internal link starts with `/grab-it`. Keep the trailing slash on `base` in `astro.config.mjs`: without it the sitemap also lists `/grab-it`, which only redirects.

## Files

| Path | Owns |
| --- | --- |
| `docs/assets/animkit.py` | Timeline helpers and drawings shared by the generators |
| `docs/assets/demo.py`, `demo_gif.py` | `demo.svg`, and the README's `demo.gif` rendered from it |
| `docs/assets/social.py` | `public/social.png`, the preview shown when a link to the site is shared |
| `docs/assets/tours.py` | The four tour SVGs in `src/components/landing/tours/` |
| `src/styles/tokens.css`, `theme.css` | Site colours, and Starlight restyled with them |
| `src/components/starlight/` | Starlight components replaced with ours: the site title, and the footer |
| `src/components/landing/` | The landing page: hero demo, tour, downloads, 3D field |
| `public/install.sh` | The one-line installer; see [releases](../releases.md#the-manifest) |
| `public/google8995e554d35e06f2.html` | Proves ownership to Google Search Console; removing it ends the verification |

## The newest build

Every merge that touches the docs publishes the site, but Stable copies get a build only once it is promoted. The footer of every docs page says so, so a page describes what `main` does and need not say which version has it.

## Generated animations

Edit the Python, never the SVG or GIF. Run `npm ci` first, because the fonts are embedded from `node_modules`. From the repository root:

```sh
python3 docs/assets/demo.py docs/assets/demo.svg
python3 docs/assets/demo_gif.py docs/assets/demo.svg docs/assets/demo.gif
python3 docs/assets/social.py src/grab-it-docs/public/social.png
python3 docs/assets/tours.py                  # all four tours
python3 docs/assets/tours.py capture video    # only these
```

`demo_gif.py` and `social.py` need Chrome, Chromium or Edge (`CHROME` names the binary). `demo_gif.py` also needs ffmpeg, and takes about two minutes.

`TourAnimation.tsx` shows a tour as an `<img>`, which keeps the SVG's ids and keyframes out of the page. It pauses by showing the SVG again with its animations held at the current moment.

## Landing page

- **Hero demo.** `hero/scene.ts` builds the markup at build time in a fixed 1280×720 world, `hero/timeline.ts` says when each thing happens and where the pointer is, and `hero/player.ts` draws any second of it. The selection and arrow are drawn from the pointer's position, so they cannot drift from it. To change the workflow, edit `buildTimeline()` and `pointerKeys()`.
- Without JavaScript the hero shows its poster, the editor with the finished arrow. Keep the static markup complete.
- **Tour.** Beside the chapters, a script shows one animation at a time. The others are `visibility: hidden`, so that `Tab` and screen readers skip them. On a narrow screen, and without JavaScript, each chapter holds its own animation instead.
- The box drawn around "Mark it." is an SVG without a `viewBox`, sized in percentages. Scaling it and keeping the stroke's width would measure its dashes in screen pixels, and the box would never close.
- **Reduced motion.** The demos still play, but the hero stays face-on, and the field stops following the scroll and the pointer.
- **3D field.** `field.ts` uses three.js. It loads only when the page is idle, so that it never delays the first paint, and removes its canvas without WebGL. A section's `data-hue` sets the frames' colour.
- Mark an element `data-reveal`, and its children `data-reveal-child`, to have them rise into view.
- `LandingLayout.astro` sets `data-theme` before the first paint, as Starlight does on the docs pages. In `tokens.css`, the light colours are written twice, once for `data-theme` and once for pages without JavaScript; change both.
