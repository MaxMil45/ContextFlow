"""Turn docs/demo/switch-demo.html into docs/images/switch.gif.

Each frame is a headless Microsoft Edge screenshot of the page at one time
(?t=...), and Pillow joins them. Needs Edge and `pip install pillow`.

    python docs/demo/make-gif.py
"""

import shutil
import subprocess
import sys
import tempfile
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

from PIL import Image

ROOT = Path(__file__).resolve().parents[2]
PAGE = ROOT / "docs" / "demo" / "switch-demo.html"
OUT = ROOT / "docs" / "images" / "switch.gif"
EDGE = Path(r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe")
DURATION = 8.4  # seconds; keep in step with DURATION in the page
FPS = 12
SIZE = (1200, 680)
OUT_WIDTH = 900


def shoot(work: Path, i: int) -> Path:
    t = i / FPS
    png = work / f"{i:04d}.png"
    profile = work / f"profile-{i}"
    subprocess.run(
        [
            str(EDGE), "--headless=new", "--disable-gpu", "--hide-scrollbars",
            "--force-device-scale-factor=1", f"--window-size={SIZE[0]},{SIZE[1]}",
            f"--user-data-dir={profile}", f"--screenshot={png}",
            f"{PAGE.as_uri()}?t={t:.3f}",
        ],
        check=True, capture_output=True, timeout=60,
    )
    shutil.rmtree(profile, ignore_errors=True)
    return png


def main() -> int:
    if not EDGE.exists():
        print(f"Microsoft Edge not found at {EDGE}", file=sys.stderr)
        return 1
    count = int(DURATION * FPS)
    with tempfile.TemporaryDirectory() as tmp:
        work = Path(tmp)
        with ThreadPoolExecutor(max_workers=6) as pool:
            pngs = list(pool.map(lambda i: shoot(work, i), range(count)))
        height = round(SIZE[1] * OUT_WIDTH / SIZE[0])
        frames = [
            Image.open(p).convert("RGB").resize((OUT_WIDTH, height), Image.LANCZOS)
            .quantize(colors=128, method=Image.Quantize.MEDIANCUT, dither=Image.Dither.NONE)
            for p in pngs
        ]
    durations = [round(1000 / FPS)] * len(frames)
    durations[-1] = 1200  # hold the last frame before looping
    OUT.parent.mkdir(parents=True, exist_ok=True)
    frames[0].save(OUT, save_all=True, append_images=frames[1:], duration=durations,
                   loop=0, optimize=True, disposal=1)
    print(f"{OUT} ({len(frames)} frames, {OUT.stat().st_size / 1e6:.1f} MB)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
