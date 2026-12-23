"""Turns the shots of take.sh into the pictures of the README and the docs. Needs Pillow."""
import pathlib

from PIL import Image

root = pathlib.Path(__file__).resolve().parents[2]
raw, out = root / "target/doc-shots", root / "site/public/screenshots"
out.mkdir(parents=True, exist_ok=True)
for shot in raw.glob("*.png"):
    picture = Image.open(shot).convert("RGB")
    picture = picture.resize((1920, round(picture.height * 1920 / picture.width)), Image.LANCZOS)
    picture.save(out / f"{shot.stem}.webp", quality=88, method=6)
