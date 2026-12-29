"""Draw a home of the catalogue as an architect's sheet in English, to import it in the film.

    python plan_sheet.py PLAN.json OUT.png"""

import json
import math
import sys

from PIL import Image, ImageDraw, ImageFont

ENGLISH = {
    "Séjour / cuisine": "Living room / Kitchen", "Suite parentale": "Primary bedroom", "Salle d'eau suite": "Shower room",
    "Salle de bain": "Bathroom", "Dégagement": "Hallway", "Entrée": "Entry", "Buanderie": "Laundry", "Séjour": "Living room",
    "Cuisine": "Kitchen", "Bureau": "Office", "Salle d'eau": "Shower room", "WC": "WC", "Palier": "Landing",
}
SCALE, DRAW = 118, 3  # Pixels per metre of the sheet, and how much finer it is drawn first.
INK, THIN = (24, 26, 30), (70, 74, 82)


def main(source, target):
    plan = json.load(open(source))
    walls = plan["walls"]
    xs = [p[0] for w in walls for p in (w["start"], w["end"])]
    zs = [p[1] for w in walls for p in (w["start"], w["end"])]
    margin = (1.6, 1.9)
    size = [int((max(v) - min(v) + 2 * m) * SCALE) for v, m in zip((xs, zs), margin)]
    s = SCALE * DRAW
    page = Image.new("RGB", [v * DRAW for v in size], (255, 255, 255))
    pen = ImageDraw.Draw(page)
    at = lambda x, z: ((x - min(xs) + margin[0]) * s, (z - min(zs) + margin[1]) * s)
    face = lambda height, index: ImageFont.truetype("/System/Library/Fonts/HelveticaNeue.ttc", int(height * s), index=index)

    for wall in walls:
        (ax, az), (bx, bz), thick = wall["start"], wall["end"], wall["thickness"]
        long = math.hypot(bx - ax, bz - az)
        d, n = ((bx - ax) / long, (bz - az) / long), (-(bz - az) / long, (bx - ax) / long)
        point = lambda along, out: at(ax + d[0] * along + n[0] * out, az + d[1] * along + n[1] * out)
        start = 0
        openings = sorted(wall.get("openings", []), key=lambda o: o["offset"])
        for o in openings + [{"offset": long, "width": 0, "kind": "end"}]:
            pen.polygon([point(start, -thick / 2), point(o["offset"], -thick / 2), point(o["offset"], thick / 2), point(start, thick / 2)], fill=INK)
            start = o["offset"] + o["width"]
        for o in openings:
            a, b = o["offset"], o["offset"] + o["width"]
            if o["kind"] == "glazing":
                for out in (-thick / 2, -0.02, 0.02, thick / 2):
                    pen.line([point(a, out), point(b, out)], fill=THIN, width=4)
                for end in (a, b):
                    pen.line([point(end, -thick / 2), point(end, thick / 2)], fill=THIN, width=4)
            elif o["kind"] in ("door", "entrance"):
                side = 1 if o.get("swing", "left") == "right" else -1
                hinge, other = (a, b) if o.get("hinge", "start") == "start" else (b, a)
                face_out = side * thick / 2
                arc = []
                for k in range(25):
                    angle = math.pi / 2 * k / 24
                    along = hinge + (other - hinge) * math.cos(angle)
                    arc.append(point(along, face_out + side * o["width"] * math.sin(angle)))
                pen.line(arc, fill=THIN, width=4)
                pen.line([point(hinge, face_out), arc[-1]], fill=INK, width=10)
    for room in plan["rooms"]:
        x, z = at(*room["label"])
        name = ENGLISH.get(room["name"], room["name"].replace("Chambre", "Bedroom"))
        pen.text((x, z - 0.13 * s), name, font=face(0.23, 10), fill=INK, anchor="mm")
        pen.text((x, z + 0.20 * s), f"{room['source_area']:.2f} m²", font=face(0.21, 0), fill=THIN, anchor="mm")
    # Overall dimensions.
    x0, x1, z0, z1 = min(xs), max(xs), min(zs), max(zs)
    for a, b, text in (((x0, z0 - 0.7), (x1, z0 - 0.7), f"{x1 - x0:.2f}"), ((x0 - 0.7, z0), (x0 - 0.7, z1), f"{z1 - z0:.2f}")):
        pen.line([at(*a), at(*b)], fill=THIN, width=3)
        flat = a[1] == b[1]
        for end in (a, b):
            tick = 0.09
            pen.line([at(end[0] - tick, end[1] + tick), at(end[0] + tick, end[1] - tick)], fill=INK, width=7)
        label = Image.new("L", (int(1.1 * s), int(0.34 * s)), 0)
        ImageDraw.Draw(label).text((label.width / 2, label.height / 2), text, font=face(0.21, 0), fill=255, anchor="mm")
        if not flat:
            label = label.rotate(90, expand=True)
        mid = at((a[0] + b[0]) / 2 - (0 if flat else 0.24), (a[1] + b[1]) / 2 - (0.24 if flat else 0))
        page.paste(THIN, (int(mid[0] - label.width / 2), int(mid[1] - label.height / 2)), label)
    pen.text(at(x0, z1 + 0.75), "House 215  –  Ground floor plan  –  1:100", font=face(0.25, 1), fill=INK, anchor="lm")
    page.resize(size, Image.LANCZOS).save(target)
    print(size)


main(*sys.argv[1:])
