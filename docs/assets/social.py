import argparse
import base64
import subprocess
import tempfile
from pathlib import Path

from demo_gif import find_browser

ROOT = Path(__file__).resolve().parents[2]
FONT = ROOT / "node_modules/@fontsource-variable/instrument-sans/files/instrument-sans-latin-wght-normal.woff2"
EDITOR = ROOT / "src/grab-it-docs/src/assets/image-editor/editor.png"
LOGO = ROOT / "src/grab-it-docs/public/favicon.svg"
WIDTH, HEIGHT = 1200, 630


def data_uri(path, mime):
    return f"data:{mime};base64,{base64.b64encode(path.read_bytes()).decode()}"


def page():
    return f"""<!doctype html>
<meta charset="utf-8">
<style>
@font-face {{ font-family: Sans; font-weight: 400 700; src: url({data_uri(FONT, "font/woff2")}) }}
* {{ box-sizing: border-box; margin: 0 }}
body {{
  position: relative; width: {WIDTH}px; height: {HEIGHT}px; overflow: hidden;
  background: radial-gradient(ellipse 70% 80% at 50% 105%, rgb(110 132 255 / 38%), transparent), #0c0d0f;
  color: #ecedef; font-family: Sans; text-align: center;
}}
.brand {{ display: flex; align-items: center; justify-content: center; gap: 14px; padding-top: 44px; font-size: 32px; font-weight: 650 }}
.brand img {{ width: 42px; height: 42px }}
h1 {{ margin-top: 30px; font-size: 92px; line-height: 1; letter-spacing: -.05em; font-weight: 600; white-space: nowrap }}
.mark {{ position: relative; display: inline-block; margin: 0 .16em; padding: 0 .1em .04em; border-radius: 8px; box-shadow: 0 0 0 4px #ff8a7a }}
.step {{
  position: absolute; right: -20px; top: -20px; width: 40px; height: 40px; border-radius: 50%;
  background: #ff8a7a; color: #16080a; font-size: 24px; font-weight: 700; line-height: 40px; letter-spacing: 0;
}}
p {{ margin-top: 30px; font-size: 30px; color: #9a9ea7 }}
.editor {{
  position: absolute; left: 130px; top: 336px; width: 940px; height: 610px; border-radius: 14px;
  background: url({data_uri(EDITOR, "image/png")}) 50% 45% / 966px auto;
  box-shadow: 0 0 0 1px rgb(255 255 255 / 16%), 0 -10px 90px rgb(130 151 255 / 30%);
}}
</style>
<div class="brand"><img src="{data_uri(LOGO, "image/svg+xml")}">Grab-it</div>
<h1>Capture it. <span class="mark">Mark it.<span class="step">1</span></span> Paste it.</h1>
<p>Free screenshots and screen recording for Windows, macOS and Linux</p>
<div class="editor"></div>
"""


def main():
    ap = argparse.ArgumentParser(description="Render the image shown when a link to the docs site is shared.")
    ap.add_argument("png", type=Path)
    args = ap.parse_args()

    with tempfile.TemporaryDirectory() as tmp:
        tmp = Path(tmp)
        source = tmp / "social.html"
        source.write_text(page(), encoding="utf-8")
        shot = tmp / "social.png"
        subprocess.run(
            [find_browser(), "--headless=new", "--disable-gpu", "--no-first-run", "--hide-scrollbars",
             f"--user-data-dir={tmp / 'profile'}", "--force-device-scale-factor=1",
             f"--window-size={WIDTH},{HEIGHT}", f"--screenshot={shot}", source.as_uri()],
            check=True, capture_output=True, timeout=120)
        args.png.write_bytes(shot.read_bytes())
    print(f"wrote {args.png}")


if __name__ == "__main__":
    main()
