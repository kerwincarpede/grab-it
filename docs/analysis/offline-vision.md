# Offline vision evaluation

Could Grab-it ship a small local vision model for captures in which its bundled OCR finds little text?

**Decision: not with SmolVLM-500M.** It matched OCR on caption facts, never gave a usable position, and costs a 545 MB download and about 1 GB of memory. Its speed is not the obstacle. The evidence is thin (three synthetic images, one prompt, no run on the intended 8 GB CPU-only machine), so before offering an optional download, repeat this on that machine with a larger model or a prompt written for placement.

## Results

Measured in November 2026 on an Apple M5 Pro with 48 GiB, using SmolVLM-500M-Instruct (Q8_0) in llama.cpp build 12359. OCR was Apple Vision with the settings in `ocr_vision.rs`.

| | OCR | SmolVLM-500M |
| --- | --- | --- |
| Caption facts found, of 6 | 2 | 2 (0 with the image before the text) |
| Targets located, of 3 | 1 | 0 (no coordinates in any reply) |
| Time per image, warm | 17 to 20 ms | 0.08 to 0.25 s on Metal, 0.23 to 0.55 s on CPU |
| Peak memory | not measured | 856 MB on Metal, 1,175 MB on CPU |

- OCR read both labels in the settings image and nothing in the other two.
- The model named the settings page, but not its button, and the sun, but not the mountain. It gave no usable answer for the icon.

## Repeating it

Render each SVG body in a 640 × 360 root with a white background, using one renderer for all three.

| Capture | SVG body | Caption facts | Target |
| --- | --- | --- | --- |
| Settings | `<text x="20" y="40">Settings</text><rect x="380" y="250" width="200" height="60" fill="lightblue"/><text x="400" y="285">Test connection</text>` | Settings, connection test | Test button |
| Icon only | `<circle cx="160" cy="180" r="60" fill="navy"/><path d="M145 150 L145 210 L185 180 Z" fill="white"/>` | Circular button, play symbol | Play button |
| Image heavy | `<rect width="640" height="360" fill="skyblue"/><circle cx="520" cy="80" r="40" fill="gold"/><path d="M0 360 L250 90 L480 360 Z" fill="seagreen"/>` | Mountain, sun | Sun |

1. Run llama-server on localhost with the model and its matching projector, context 4096 and one slot. Use zero GPU layers for the CPU run. `-lv 4` makes the log show how many layers were offloaded.
2. Send one image per request to `/v1/chat/completions` at temperature 0 with at most 128 output tokens. Put the text part before the image part, because the order changes the scores. Set `"cache_prompt": false` in each request, or warm times leave out reading the image.
3. Ask: "Describe the image in one sentence. Give the centre of the TARGET in pixels from the top left of this 640 by 360 image."
4. Time the load, the first request and five warm ones, and record peak memory. Cancel one streaming request after its first token, and check that the next one completes.
5. Score one point for each caption fact in the reply. A target counts as located when the given point, or the centre of the matching OCR words, falls inside it.
