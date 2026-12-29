#!/usr/bin/env python3
"""Draw the walls, openings and furniture outlines of a plan file as a reviewable SVG.

It shows the file, not the built scene: `plan_view` checks and draws that."""
import argparse
import html
import json
import math
from pathlib import Path


def draw(plan: dict) -> str:
    scale, ox, oy = 100.0, 130.0, 190.0
    elements = [
        '<svg xmlns="http://www.w3.org/2000/svg" width="1320" height="1150" viewBox="0 0 1320 1150">',
        '<rect width="1320" height="1150" fill="#f5f2eb"/>',
        '<g font-family="Arial, sans-serif" fill="#202b2b">',
        '<text x="106" y="72" font-size="34" font-weight="bold">' + html.escape(plan['name']) + '</text>',
        '<text x="106" y="112" font-size="17">Transcribed geometry · metres · ceiling ' + f'{plan["ceiling_height"]:.2f} m</text>',
    ]

    def line(a, b, color, width=1):
        elements.append(f'<line x1="{ox+a[0]*scale:.2f}" y1="{oy+a[1]*scale:.2f}" '
                        f'x2="{ox+b[0]*scale:.2f}" y2="{oy+b[1]*scale:.2f}" '
                        f'stroke="{color}" stroke-width="{width:.2f}"/>')

    for item in plan.get('furniture', []):
        if 'drawn' in item:
            (x, z), (w, d) = item['position'], item['drawn']
            elements.append(f'<rect x="{-w*scale/2:.2f}" y="{-d*scale/2:.2f}" width="{w*scale:.2f}" '
                            f'height="{d*scale:.2f}" fill="#e9e2d5" stroke="#b3a58c" '
                            f'transform="translate({ox+x*scale:.2f} {oy+z*scale:.2f}) '
                            f'rotate({-item.get("yaw", 0)})"/>')
    for wall in plan['walls']:
        a, b = wall['start'], wall['end']
        length = math.dist(a, b)
        direction = [(b[i]-a[i])/length for i in range(2)]

        def point(distance):
            return [a[i] + direction[i]*distance for i in range(2)]

        previous = 0
        for opening in wall.get('openings', []):
            start = opening['offset']
            end = start + opening['width']
            line(point(previous), point(start), '#303c3c', wall['thickness']*scale)
            if opening['kind'] == 'glazing':
                line(point(start), point(end), '#568d9a', 5)
                middle = point((start+end)/2)
                outside = -1 if a[1] < 0 else 1
                x, y = ox+middle[0]*scale, oy+(middle[1]+outside*0.32)*scale
                elements.append(f'<text x="{x}" y="{y}" text-anchor="middle" font-size="12">'
                                f'{html.escape(opening["name"])} / {opening["width"]:.2f}</text>')
            elif opening['kind'] == 'entrance':
                line(point(start), point(end), '#a88756', 4)
            elif opening['kind'] == 'door':
                # The leaf stands across the wall, on the side it swings to.
                hinge = point(end if opening.get('hinge') == 'end' else start)
                sign = -1 if opening['swing'] == 'left' else 1
                leaf = [hinge[0] - direction[1]*sign*opening['width'],
                        hinge[1] + direction[0]*sign*opening['width']]
                line(hinge, leaf, '#a88756', 2)
            previous = end
        line(point(previous), b, '#303c3c', wall['thickness']*scale)
    for room in plan['rooms']:
        x, y = [ox+room['label'][0]*scale, oy+room['label'][1]*scale]
        elements.append(f'<text x="{x}" y="{y}" text-anchor="middle" font-size="18" font-weight="bold">'
                        f'{html.escape(room["name"])}</text>')
        elements.append(f'<text x="{x}" y="{y+26}" text-anchor="middle" font-size="15" fill="#64716d">'
                        f'{room["source_area"]:g} m²</text>')
    camera = plan['camera']
    a = [camera['from'][0], camera['from'][2]]
    b = [camera['target'][0], camera['target'][2]]
    length = math.dist(a, b)
    b = [a[i]+(b[i]-a[i])/length*0.7 for i in range(2)]
    line(a, b, '#c66a3d', 3)
    elements.append(f'<circle cx="{ox+a[0]*scale}" cy="{oy+a[1]*scale}" r="7" fill="#c66a3d"/>')
    for i in range(5):
        line([0.0+i*0.5, 8.5], [0.5+i*0.5, 8.5], '#303c3c' if i % 2 == 0 else '#b7bdb4', 7)
    elements.extend([
        '<text x="130" y="1070" font-size="14">0</text>',
        '<text x="380" y="1070" font-size="14" text-anchor="end">2.5 m</text>',
        '<text x="460" y="1045" font-size="14">' + html.escape(
            f'{plan["source"]["author"]} · {plan["source"]["project"]}') + '</text>',
        '<text x="460" y="1072" font-size="14">Transcription, not a survey. Beige: furniture outlines read on the drawing.</text>',
        '<text x="460" y="1099" font-size="14">Orange: initial camera. Blue: glazing. Room areas are source annotations.</text>',
        '</g></svg>',
    ])
    return '\n'.join(elements)


def main():
    root = Path(__file__).resolve().parents[1]
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--plan', type=Path, default=root/'scenes/nantes-apartment.plan.json')
    parser.add_argument('--output', type=Path, default=root/'renders/nantes-apartment-plan.svg')
    args = parser.parse_args()
    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_text(draw(json.loads(args.plan.read_text())), encoding='utf-8')
    print(args.output)


if __name__ == '__main__':
    main()
