"""Draws the program's icon from the same shape as assets/icons/mark.svg. Needs Pillow."""
from pathlib import Path

from PIL import Image, ImageDraw

BACK, LINE, CHECK = "#14171a", "#eceae4", "#5cc8a0"


def draw(size: int) -> Image.Image:
    scale = size * 8 / 16
    image = Image.new("RGBA", (size * 8, size * 8))
    pen = ImageDraw.Draw(image)
    pen.rounded_rectangle((0, 0, size * 8 - 1, size * 8 - 1), size * 8 * 0.2, fill=BACK)
    # The mark fills less of the square on large sizes, where there is room to breathe.
    zoom = 0.92 if size <= 24 else 0.74

    def line(points, width, color):
        at = [((x - 8) * zoom * scale + 8 * scale, (y - 8) * zoom * scale + 8 * scale) for x, y in points]
        width *= zoom * scale
        pen.line(at, fill=color, width=round(width), joint="curve")
        for x, y in at:
            pen.ellipse((x - width / 2, y - width / 2, x + width / 2, y + width / 2), fill=color)

    line([(5, 2.2), (2.4, 2.2), (2.4, 13.8), (5, 13.8)], 1.5, LINE)
    line([(11, 2.2), (13.6, 2.2), (13.6, 13.8), (11, 13.8)], 1.5, LINE)
    line([(5.4, 8.3), (7.3, 10.2), (10.7, 6.2)], 1.9, CHECK)
    return image.resize((size, size), Image.LANCZOS)


sizes = [16, 20, 24, 32, 40, 48, 64, 128, 256]
drawn = [draw(s) for s in sizes]
folder = Path(__file__).parent.parent / "crates/alibi-app/assets"
drawn[-1].save(folder / "alibi.ico", sizes=[(s, s) for s in sizes], append_images=drawn[:-1])
drawn[-1].save(folder / "alibi.png")
